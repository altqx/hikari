add_library(hikari_ui_test_environment OBJECT ui_test_environment.cpp)
target_link_libraries(hikari_ui_test_environment PUBLIC hikari_ui Qt6::Core)

hikari_add_qttest(hikari_ui_line_model_tests SOURCES line_model_tests.cpp LIBRARIES hikari_ui)
hikari_add_qttest(hikari_ui_line_grid_tests SOURCES line_grid_tests.cpp LIBRARIES hikari_ui)
target_compile_definitions(hikari_ui_line_grid_tests PRIVATE HIKARI_TEST_ARTIFACT_DIR="${CMAKE_CURRENT_BINARY_DIR}/artifacts"
    HIKARI_TEST_FONT="${HIKARI_QT_PREFIX}/../../Examples/Qt-${HIKARI_QT_VERSION}/quickcontrols/wearable/WearableStyle/fonts/TitilliumWeb-Regular.ttf")
hikari_add_qttest(hikari_ui_line_grid_a11y_tests SOURCES line_grid_a11y_tests.cpp LIBRARIES hikari_ui)
hikari_add_qttest(hikari_ui_wheel_scroll_tests SOURCES wheel_scroll_tests.cpp LIBRARIES hikari_ui Qt6::QuickControls2)
# MUST KILL: each part runs from its named function up to the next part's, in shell_tests.cpp's order
hikari_add_qttest(hikari_ui_shell_tests SOURCES shell_tests.cpp next_file_folder.cpp gui_thread_clock.cpp window_menus_closed.cpp
    LIBRARIES hikari_composition Qt6::CorePrivate Qt6::QuickTest ZLIB::ZLIB Hikari::sodium
    PARTS documents
          documents2=gridGesturesSelectRanges
          panels=panelsFloatDockHideAndKeepTheirState
          panels2=saveAsOffersAssForADocumentOfAnotherFormat
          panels3=spellCheckerWindowAndEditorMarks
          translation=translationModeStacksOriginalAboveTranslated
          translation2=lineEditorMinimumFitsEveryPreset
          translation3=tagsFromOriginalUnderlineEveryRowOfAWrappedRun
          translation4=tagsFromOriginalRedoKeepsTheCarriedTags
          translation5=gridShowsTheTranslationColumnWithTheOriginal
          translation6=settingsAiPageAddsGeminiAndFoldsAwayWhenAiIsOff
          translation7=settingsAppearanceScrollsSidewaysWhenNarrow
          translation8=pluginsInstallFromTheAutomationMenu
          translation9=withAiOffShowingOrFloatingAPanelFocusesThatPanel
          translation10=gettingStartedFinishWritesEveryPage
          translation11=findAndMultireplacerFollowLegacyOwnersThroughSetDefault
          translation12=audioPanelScreenshots
          hotkeys=hotkeysPageMapsAndOkInstalls
          hotkeys2=audioBoxPlaybackModes
          hotkeys3=audioTapToTime
          visual=visualToolRailCrosshairAndCopyCoordinates
          visual2=importLyricsAddsLinesToTheOpenFileInOneStep
          video=videoRecentListsAndDialogFolders
          video2=videoFullscreenLineBoxEditsStepsAndChoosesStyles
    PART_TIMEOUT 600)
foreach(part documents documents2 visual visual2)
    foreach(mode offscreen xvfb)
        if(TEST hikari_ui_shell_tests.${part}.${mode})
            set_property(TEST hikari_ui_shell_tests.${part}.${mode} APPEND PROPERTY
                RESOURCE_LOCK hikari_ui_shell_main_window_shots)
        endif()
    endforeach()
endforeach()
hikari_add_qttest(hikari_ui_log_controller_tests SOURCES log_controller_tests.cpp LIBRARIES hikari_ui)
hikari_add_qttest(hikari_ui_command_names_tests SOURCES command_names_tests.cpp LIBRARIES hikari_ui)
hikari_add_qttest(hikari_ui_tag_buttons_tests SOURCES tag_buttons_tests.cpp LIBRARIES hikari_ui)
hikari_add_qttest(hikari_ui_line_measures_tests SOURCES line_measures_tests.cpp LIBRARIES hikari_ui)
hikari_add_qttest(hikari_ui_status_bar_tests SOURCES status_bar_tests.cpp LIBRARIES hikari_ui)
target_compile_definitions(hikari_ui_shell_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures"
    HIKARI_LUA_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/lua-fixtures"
    HIKARI_UI_SOURCE_DIR="${PROJECT_SOURCE_DIR}/src/ui"
    HIKARI_NEXT_FILE_OBSERVATIONS="${PROJECT_SOURCE_DIR}/tests/fixtures/legacy-observations/local-v3-next-file-20261013"
    HIKARI_ATTACHMENT_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/attachments"
    HIKARI_PLUGIN_FIXTURES="${PROJECT_SOURCE_DIR}/tests/plugins/fixtures"
    HIKARI_GITHUB_RELEASES="${PROJECT_SOURCE_DIR}/tests/fixtures/github-releases/releases.json"
    HIKARI_EN_CATALOG="${CMAKE_BINARY_DIR}/i18n/qm/hikarisub_en.qm"
    HIKARI_FAILING_MEDIA_HELPER="$<TARGET_FILE:hikari_failing_media_helper>"
    HIKARI_FAKE_AI_SIDECAR="$<TARGET_FILE:hikari_fake_ai_sidecar>"
    HIKARI_PLUGIN_HELPER="$<TARGET_FILE:hikari_plugin_helper>"
    HIKARI_PLUGIN_EXAMPLES="${PROJECT_SOURCE_DIR}/docs/examples"
    HIKARI_TEST_FONT="${HIKARI_QT_PREFIX}/../../Examples/Qt-${HIKARI_QT_VERSION}/quickcontrols/wearable/WearableStyle/fonts/TitilliumWeb-Regular.ttf")
target_include_directories(hikari_ui_shell_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/backends")
add_dependencies(hikari_ui_shell_tests hikari_media_fixtures hikari_media_helper hikari_failing_media_helper hikari_plugin_helper
    hikari_lua_helper hikari_automation_stage hikari_lrelease hikari_fake_ai_sidecar)
# MSVC: shell_tests.cpp outgrows an object file's default section count (C1128).
if(MSVC)
    target_compile_options(hikari_ui_shell_tests PRIVATE /bigobj)
endif()
# HIKARI_WITH_VSFILTERMOD, not _WIN32: moc under MSVC sees no compiler-predefined macros.
if(WIN32 AND HIKARI_TEST_VSFILTERMOD_DLL)
    target_compile_definitions(hikari_ui_shell_tests PRIVATE HIKARI_WITH_VSFILTERMOD
        HIKARI_TEST_ARTIFACT_DIR="${CMAKE_CURRENT_BINARY_DIR}/artifacts")
    add_custom_command(TARGET hikari_ui_shell_tests POST_BUILD
        COMMAND "${CMAKE_COMMAND}" -E make_directory "$<TARGET_FILE_DIR:hikari_ui_shell_tests>/Csri"
        COMMAND "${CMAKE_COMMAND}" -E copy_if_different "${HIKARI_TEST_VSFILTERMOD_DLL}"
            "$<TARGET_FILE_DIR:hikari_ui_shell_tests>/Csri/VSFiltermod.dll"
        VERBATIM)
endif()
if(NOT WIN32)
    foreach(scale 100 150)
        math(EXPR whole "${scale} / 100")
        math(EXPR part "${scale} % 100")
        add_test(NAME hikari_ui_shell_tests.screen1280scale${scale}
            COMMAND $<TARGET_FILE:hikari_ui_shell_tests> styleEditorFitsTheScreen)
        set_tests_properties(hikari_ui_shell_tests.screen1280scale${scale} PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=${CMAKE_CURRENT_SOURCE_DIR}/screen-1280x800.json;QT_SCALE_FACTOR=${whole}.${part}"
            LABELS "qttest;offscreen" TIMEOUT 120)
    endforeach()
endif()
hikari_add_spix_test(hikari_ui_editor_workflow SOURCES editor_workflow.cpp LIBRARIES hikari_composition
    DEFINITIONS HIKARI_FIXTURE_DIR="${PROJECT_SOURCE_DIR}/docs/fixtures/approved-departures")
hikari_add_qttest(hikari_ui_line_editor_a11y_tests SOURCES line_editor_a11y_tests.cpp
    LIBRARIES hikari_composition hikari_a11y_testing)
hikari_add_spix_test(hikari_ui_line_fields_workflow SOURCES line_fields_workflow.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_automation_dialog_tests SOURCES automation_dialog_tests.cpp
    LIBRARIES hikari_ui hikari_uiplugin hikari_backends)
target_compile_definitions(hikari_ui_automation_dialog_tests PRIVATE
    HIKARI_LUA_HELPER="$<TARGET_FILE:hikari_lua_helper>"
    HIKARI_LUA_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/lua-fixtures"
    HIKARI_LUA_INCLUDE="${PROJECT_SOURCE_DIR}/Automation/automation/Include"
    HIKARI_CAPTURE_PROBE="${PROJECT_SOURCE_DIR}/tests/fixtures/legacy-cases/automation/capture-probe.lua"
    HIKARI_LEGACY_PLAN="${PROJECT_SOURCE_DIR}/tests/fixtures/legacy-cases/plan.json"
    HIKARI_TEST_ARTIFACT_DIR="${CMAKE_CURRENT_BINARY_DIR}/artifacts")
add_dependencies(hikari_ui_automation_dialog_tests hikari_lua_helper)
hikari_add_qttest(hikari_ui_presenter_tests SOURCES presenter_tests.cpp
    LIBRARIES hikari_ui hikari_backends hikari_image_testing)
target_compile_definitions(hikari_ui_presenter_tests PRIVATE
    HIKARI_TEST_FONT="${HIKARI_QT_PREFIX}/../../Examples/Qt-${HIKARI_QT_VERSION}/quickcontrols/wearable/WearableStyle/fonts/TitilliumWeb-Regular.ttf"
    HIKARI_TEST_ARTIFACT_DIR="${CMAKE_CURRENT_BINARY_DIR}/artifacts/presenter"
    HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>"
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_presenter_tests hikari_media_helper hikari_media_fixtures)
target_link_libraries(hikari_ui_presenter_tests PRIVATE Qt6::GuiPrivate)
hikari_add_qttest(hikari_ui_automation_manager_tests SOURCES automation_manager_ui_tests.cpp
    LIBRARIES hikari_ui hikari_uiplugin hikari_backends)
target_compile_definitions(hikari_ui_automation_manager_tests PRIVATE
    HIKARI_LUA_HELPER="$<TARGET_FILE:hikari_lua_helper>"
    HIKARI_LUA_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/lua-fixtures"
    HIKARI_LUA_INCLUDE="${PROJECT_SOURCE_DIR}/Automation/automation/Include")
add_dependencies(hikari_ui_automation_manager_tests hikari_lua_helper)
hikari_add_qttest(hikari_ui_split_render_tests SOURCES split_render_tests.cpp
    LIBRARIES hikari_ui hikari_backends)
target_compile_definitions(hikari_ui_split_render_tests PRIVATE
    HIKARI_TEST_FONT="${HIKARI_QT_PREFIX}/../../Examples/Qt-${HIKARI_QT_VERSION}/quickcontrols/wearable/WearableStyle/fonts/TitilliumWeb-Regular.ttf")
hikari_add_qttest(hikari_ui_automation_services_tests SOURCES automation_services_ui_tests.cpp
    LIBRARIES hikari_ui hikari_uiplugin hikari_backends)
target_compile_definitions(hikari_ui_automation_services_tests PRIVATE
    HIKARI_TEST_FONT="${HIKARI_QT_PREFIX}/../../Examples/Qt-${HIKARI_QT_VERSION}/quickcontrols/wearable/WearableStyle/fonts/TitilliumWeb-Regular.ttf"
    HIKARI_LATE_TEST_FONT="${HIKARI_QT_PREFIX}/../../Examples/Qt-${HIKARI_QT_VERSION}/quick/text/fonts/content/fonts/tarzeau_ocr_a.ttf"
    HIKARI_LUA_HELPER="$<TARGET_FILE:hikari_lua_helper>"
    HIKARI_LUA_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/lua-fixtures"
    HIKARI_LUA_INCLUDE="${PROJECT_SOURCE_DIR}/Automation/automation/Include"
    HIKARI_VISUAL_T3_MEASURE_CASES="${PROJECT_SOURCE_DIR}/tests/fixtures/legacy-cases/inputs/visual-t3-measure-cases.txt"
    HIKARI_VISUAL_T3_MEASURE_OBSERVATIONS="${PROJECT_SOURCE_DIR}/tests/fixtures/legacy-observations/local-t3-measure-20261012/observations.jsonl")
add_dependencies(hikari_ui_automation_services_tests hikari_lua_helper)
hikari_add_spix_test(hikari_ui_video_workflow SOURCES video_workflow.cpp LIBRARIES hikari_composition
    DEFINITIONS HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>"
                HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_video_workflow hikari_media_helper hikari_media_fixtures)
hikari_add_spix_test(hikari_ui_status_workflow SOURCES status_workflow.cpp LIBRARIES hikari_composition
    DEFINITIONS HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>"
                HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_status_workflow hikari_media_helper hikari_media_fixtures)
hikari_add_spix_test(hikari_ui_video_fullscreen_workflow SOURCES video_fullscreen_workflow.cpp
    LIBRARIES hikari_composition Qt6::GuiPrivate
    DEFINITIONS HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>"
                HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_video_fullscreen_workflow hikari_media_helper hikari_media_fixtures)
if(NOT WIN32)
    add_test(NAME hikari_ui_video_fullscreen_workflow.twoscreens
        COMMAND $<TARGET_FILE:hikari_ui_video_fullscreen_workflow> --monitors 2)
    set_tests_properties(hikari_ui_video_fullscreen_workflow.twoscreens PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=${CMAKE_CURRENT_SOURCE_DIR}/fullscreen-two-screens.json"
        LABELS "ui;offscreen" TIMEOUT 120 RESOURCE_LOCK hikari_ui_video_fullscreen_workflow)
    add_test(NAME hikari_ui_video_fullscreen_workflow.secondprimary
        COMMAND $<TARGET_FILE:hikari_ui_video_fullscreen_workflow> --monitors 2 --primary-second)
    set_tests_properties(hikari_ui_video_fullscreen_workflow.secondprimary PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=${CMAKE_CURRENT_SOURCE_DIR}/fullscreen-two-screens.json"
        LABELS "ui;offscreen" TIMEOUT 120 RESOURCE_LOCK hikari_ui_video_fullscreen_workflow)
endif()
hikari_add_spix_test(hikari_ui_playback_workflow SOURCES playback_workflow.cpp gui_thread_clock.cpp LIBRARIES hikari_composition
    DEFINITIONS HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>"
                HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_playback_workflow hikari_media_helper hikari_media_fixtures)
hikari_add_spix_test(hikari_ui_seek_then_play SOURCES seek_then_play.cpp LIBRARIES hikari_composition Qt6::Test
    DEFINITIONS HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>"
                HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_seek_then_play hikari_media_helper hikari_media_fixtures)
if(WIN32)
    hikari_add_spix_test(hikari_ui_directshow_workflow SOURCES directshow_workflow.cpp LIBRARIES hikari_composition
        DEFINITIONS HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>"
                    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
    add_dependencies(hikari_ui_directshow_workflow hikari_media_helper hikari_media_fixtures)
    target_include_directories(hikari_ui_directshow_workflow PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
    target_link_libraries(hikari_ui_directshow_workflow PRIVATE strmiids winmm ole32)
    set_tests_properties(hikari_ui_directshow_workflow.offscreen PROPERTIES SKIP_RETURN_CODE 77)
endif()
hikari_add_spix_test(hikari_ui_grid_workflow SOURCES grid_workflow.cpp LIBRARIES hikari_composition)
hikari_add_spix_test(hikari_ui_clipboard_workflow SOURCES clipboard_workflow.cpp LIBRARIES hikari_composition)
hikari_add_spix_test(hikari_ui_history_workflow SOURCES history_workflow.cpp LIBRARIES hikari_composition)
hikari_add_spix_test(hikari_ui_audio_timing_workflow SOURCES audio_timing_workflow.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_close_review_tests SOURCES close_review_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_file_session_popups_tests SOURCES file_session_popups_tests.cpp LIBRARIES hikari_composition
    PARTS bars bars2=aFileGoneAfterItsBarKeepsTheBar)
target_include_directories(hikari_ui_file_session_popups_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
set_tests_properties(hikari_ui_file_session_popups_tests.bars.offscreen
    hikari_ui_file_session_popups_tests.bars2.offscreen PROPERTIES PROCESSORS 2)
find_package(Qt6 ${HIKARI_QT_VERSION} EXACT REQUIRED COMPONENTS QmlPrivate)
hikari_add_qttest(hikari_ui_cold_start_tests SOURCES cold_start_tests.cpp LIBRARIES hikari_composition Qt6::QmlPrivate)
target_compile_definitions(hikari_ui_cold_start_tests PRIVATE HIKARI_PLUGIN_HELPER="$<TARGET_FILE:hikari_plugin_helper>")
add_dependencies(hikari_ui_cold_start_tests hikari_plugin_helper)
hikari_add_qttest(hikari_ui_grammar_tests SOURCES grammar_ui_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_grammar_tests PRIVATE HIKARI_HARPER_LS="${HIKARI_HARPER_LS}")
foreach(mode offscreen xvfb native)
    if(TEST hikari_ui_grammar_tests.${mode})
        set_tests_properties(hikari_ui_grammar_tests.${mode} PROPERTIES TIMEOUT 300)
    endif()
endforeach()
hikari_add_qttest(hikari_ui_problems_tests SOURCES problems_ui_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_theme_startup_tests SOURCES theme_startup_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_open_reload_tests SOURCES open_reload_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_open_reload_tests PRIVATE
    HIKARI_LYRICS_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/lyrics")
hikari_add_qttest(hikari_ui_recovery_tests SOURCES recovery_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_attachments_tests SOURCES attachments_tests.cpp LIBRARIES hikari_composition)
target_include_directories(hikari_ui_attachments_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
target_compile_definitions(hikari_ui_attachments_tests PRIVATE
    HIKARI_ATTACHMENT_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/attachments")
hikari_add_qttest(hikari_ui_automation_hotkeys_tests SOURCES automation_hotkeys_ui_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_automation_hotkeys_tests PRIVATE
    HIKARI_AUTOLOAD_DIR="${HIKARI_AUTOMATION_STAGE}/Autoload"
    HIKARI_LUA_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/lua-fixtures")
add_dependencies(hikari_ui_automation_hotkeys_tests hikari_lua_helper hikari_automation_stage)
hikari_add_qttest(hikari_ui_automation_progress_tests SOURCES automation_progress_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_automation_progress_tests PRIVATE
    HIKARI_LUA_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/lua-fixtures")
add_dependencies(hikari_ui_automation_progress_tests hikari_lua_helper hikari_automation_stage)
hikari_add_qttest(hikari_ui_automation_packages_tests SOURCES automation_packages_tests.cpp
    LIBRARIES hikari_composition Qt6::Network)
target_compile_definitions(hikari_ui_automation_packages_tests PRIVATE
    HIKARI_AUTOMATION_ROOT="${HIKARI_AUTOMATION_ROOT}"
    HIKARI_THIRDPARTY_RUNS="${PROJECT_SOURCE_DIR}/tests/fixtures/automation-thirdparty/runs.json")
add_dependencies(hikari_ui_automation_packages_tests hikari_lua_helper hikari_automation_stage)
target_include_directories(hikari_ui_automation_packages_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
hikari_add_qttest(hikari_ui_automation_reset_tests SOURCES automation_reset_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_automation_reset_ui_tests SOURCES automation_reset_ui_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets Qt6::Network)
target_compile_definitions(hikari_ui_automation_reset_ui_tests PRIVATE HIKARI_AUTOMATION_ROOT="${HIKARI_AUTOMATION_ROOT}")
target_include_directories(hikari_ui_automation_reset_ui_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
add_dependencies(hikari_ui_automation_reset_ui_tests hikari_lua_helper hikari_automation_stage)
hikari_add_qttest(hikari_ui_automation_runs_tests SOURCES automation_runs_tests.cpp LIBRARIES hikari_ui)
hikari_add_qttest(hikari_ui_automation_document_scripts_tests SOURCES automation_document_scripts_tests.cpp
    LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_automation_document_scripts_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures"
    HIKARI_LUA_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/lua-fixtures"
    HIKARI_LUA_INCLUDE="${HIKARI_AUTOMATION_STAGE}/Include"
    HIKARI_S4_OBSERVATIONS="${PROJECT_SOURCE_DIR}/tests/fixtures/legacy-observations/local-s4-document-scripts-20261013/s4.json"
    HIKARI_S4_WINDOWS_OBSERVATIONS="${PROJECT_SOURCE_DIR}/tests/fixtures/legacy-observations/local-s4-document-scripts-20261013/s4-windows.json"
    HIKARI_S4_SCRIPTS="${PROJECT_SOURCE_DIR}/tests/fixtures/legacy-cases/automation/document-scripts")
add_dependencies(hikari_ui_automation_document_scripts_tests hikari_lua_helper hikari_automation_stage
    hikari_media_helper hikari_media_fixtures)
hikari_add_qttest(hikari_ui_automation_repeat_tests SOURCES automation_repeat_tests.cpp
    LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_automation_repeat_tests PRIVATE
    HIKARI_LUA_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/lua-fixtures")
add_dependencies(hikari_ui_automation_repeat_tests hikari_lua_helper hikari_automation_stage)
hikari_add_qttest(hikari_ui_automation_submenus_tests SOURCES automation_submenus_tests.cpp
    LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_automation_submenus_tests PRIVATE
    HIKARI_LUA_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/lua-fixtures")
add_dependencies(hikari_ui_automation_submenus_tests hikari_lua_helper hikari_automation_stage)
hikari_add_qttest(hikari_ui_automation_menu_checks_tests SOURCES automation_menu_checks_tests.cpp
    LIBRARIES hikari_composition)
add_dependencies(hikari_ui_automation_menu_checks_tests hikari_lua_helper hikari_automation_stage)
hikari_add_qttest(hikari_ui_template_editor_tests SOURCES template_editor_tests.cpp
    LIBRARIES hikari_ui hikari_uiplugin hikari_backends
    PARTS listing matching=anUndoneApplyMatchesAgain applying=aFailedMatchIsNotKept)
target_compile_definitions(hikari_ui_template_editor_tests PRIVATE
    HIKARI_LUA_HELPER="$<TARGET_FILE:hikari_lua_helper>"
    HIKARI_LUA_INCLUDE="${HIKARI_AUTOMATION_STAGE}/Include"
    HIKARI_KARAOKE_CORPUS="${PROJECT_SOURCE_DIR}/tests/backends/karaoke-corpus"
    HIKARI_KARAOKE_PRESET_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/karaoke-presets")
target_include_directories(hikari_ui_template_editor_tests PRIVATE "${PROJECT_SOURCE_DIR}/src/ui" "${PROJECT_SOURCE_DIR}/tests/support")
add_dependencies(hikari_ui_template_editor_tests hikari_lua_helper hikari_automation_stage)
hikari_add_qttest(hikari_ui_node_effects_controller_tests SOURCES node_effects_controller_tests.cpp
    LIBRARIES hikari_ui OFFSCREEN_ONLY)
target_compile_definitions(hikari_ui_node_effects_controller_tests PRIVATE
    HIKARI_KARAOKE_PRESET_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/karaoke-presets"
    HIKARI_QM_DIR="${CMAKE_BINARY_DIR}/i18n/qm")
add_dependencies(hikari_ui_node_effects_controller_tests hikari_lrelease)
target_include_directories(hikari_ui_node_effects_controller_tests PRIVATE "${PROJECT_SOURCE_DIR}/src/ui")
hikari_add_qttest(hikari_ui_node_canvas_tests SOURCES node_canvas_tests.cpp LIBRARIES hikari_ui hikari_uiplugin OFFSCREEN_ONLY)
target_compile_definitions(hikari_ui_node_canvas_tests PRIVATE
    HIKARI_KARAOKE_PRESET_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/karaoke-presets")
target_include_directories(hikari_ui_node_canvas_tests PRIVATE "${PROJECT_SOURCE_DIR}/src/ui")
hikari_add_qttest(hikari_ui_node_form_tests SOURCES node_form_tests.cpp LIBRARIES hikari_ui hikari_uiplugin OFFSCREEN_ONLY)
target_compile_definitions(hikari_ui_node_form_tests PRIVATE
    HIKARI_KARAOKE_PRESET_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/karaoke-presets")
target_include_directories(hikari_ui_node_form_tests PRIVATE "${PROJECT_SOURCE_DIR}/src/ui")
hikari_add_qttest(hikari_ui_node_compare_tests SOURCES node_compare_tests.cpp LIBRARIES hikari_ui hikari_uiplugin OFFSCREEN_ONLY)
target_compile_definitions(hikari_ui_node_compare_tests PRIVATE
    HIKARI_KARAOKE_PRESET_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/karaoke-presets")
target_include_directories(hikari_ui_node_compare_tests PRIVATE "${PROJECT_SOURCE_DIR}/src/ui")
hikari_add_qttest(hikari_ui_node_sources_tests SOURCES node_sources_tests.cpp LIBRARIES hikari_ui hikari_uiplugin OFFSCREEN_ONLY)
target_compile_definitions(hikari_ui_node_sources_tests PRIVATE
    HIKARI_KARAOKE_PRESET_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/karaoke-presets")
target_include_directories(hikari_ui_node_sources_tests PRIVATE "${PROJECT_SOURCE_DIR}/src/ui")
hikari_add_qttest(hikari_ui_node_add_tests SOURCES node_add_tests.cpp LIBRARIES hikari_ui hikari_uiplugin OFFSCREEN_ONLY)
target_compile_definitions(hikari_ui_node_add_tests PRIVATE
    HIKARI_KARAOKE_PRESET_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/karaoke-presets"
    HIKARI_EN_CATALOG="${CMAKE_BINARY_DIR}/i18n/qm/hikarisub_en.qm")
add_dependencies(hikari_ui_node_add_tests hikari_lrelease)
target_include_directories(hikari_ui_node_add_tests PRIVATE "${PROJECT_SOURCE_DIR}/src/ui")
hikari_add_qttest(hikari_ui_tag_list_controller_tests SOURCES tag_list_controller_tests.cpp LIBRARIES hikari_ui OFFSCREEN_ONLY)
target_include_directories(hikari_ui_tag_list_controller_tests PRIVATE "${PROJECT_SOURCE_DIR}/src/ui")
hikari_add_qttest(hikari_ui_template_editor_shell_tests SOURCES template_editor_shell_tests.cpp
    LIBRARIES hikari_composition
    PARTS editing previews=aFileRunsNoCodeUntilTheUserPreviewsIt outcomes=anApplyWithAProblemNamesItAndShowsTheLine)
target_include_directories(hikari_ui_template_editor_shell_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
target_compile_definitions(hikari_ui_template_editor_shell_tests PRIVATE
    HIKARI_KARAOKE_CORPUS="${PROJECT_SOURCE_DIR}/tests/backends/karaoke-corpus")
add_dependencies(hikari_ui_template_editor_shell_tests hikari_lua_helper hikari_automation_stage)
hikari_add_qttest(hikari_ui_karaoke_report_tests SOURCES karaoke_report_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_karaoke_report_tests PRIVATE
    HIKARI_KARAOKE_CORPUS="${PROJECT_SOURCE_DIR}/tests/backends/karaoke-corpus")
add_dependencies(hikari_ui_karaoke_report_tests hikari_lua_helper hikari_automation_stage)
hikari_add_qttest(hikari_ui_automation_resolution_tests SOURCES automation_resolution_tests.cpp
    LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_automation_resolution_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures"
    HIKARI_LUA_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/lua-fixtures")
add_dependencies(hikari_ui_automation_resolution_tests hikari_lua_helper hikari_automation_stage
    hikari_media_helper hikari_media_fixtures)
hikari_add_spix_test(hikari_ui_close_workflow SOURCES close_workflow.cpp LIBRARIES hikari_composition)
hikari_add_spix_test(hikari_ui_open_workflow SOURCES open_workflow.cpp LIBRARIES hikari_composition)
hikari_add_spix_test(hikari_ui_automation_workflow SOURCES automation_workflow.cpp LIBRARIES hikari_composition
    DEFINITIONS HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>"
                HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures"
                HIKARI_AUTOLOAD_DIR="${HIKARI_AUTOMATION_STAGE}/Autoload"
                HIKARI_LUA_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/lua-fixtures")
add_dependencies(hikari_ui_automation_workflow hikari_media_helper hikari_media_fixtures hikari_lua_helper
    hikari_automation_stage)
hikari_add_qttest(hikari_ui_docking_qualification_tests SOURCES docking_qualification_tests.cpp left_button_held.cpp
    LIBRARIES hikari_ui hikari_uiplugin KDAB::kddockwidgets Qt6::Quick Qt6::QuickControls2)
target_link_libraries(hikari_ui_docking_qualification_tests PRIVATE Qt6::GuiPrivate)
foreach(scale 125 150 175 200)
    math(EXPR whole "${scale} / 100")
    math(EXPR part "${scale} % 100")
    hikari_qttest_output(output hikari_ui_docking_qualification_tests.scale${scale})
    add_test(NAME hikari_ui_docking_qualification_tests.scale${scale}
        COMMAND $<TARGET_FILE:hikari_ui_docking_qualification_tests> floatingHeaderDocksByItsTitle
            wholeFloatingHeaderDocks floatingHeaderHasNoSystemMoveArea ${output})
    set_tests_properties(hikari_ui_docking_qualification_tests.scale${scale} PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen;QT_SCALE_FACTOR=${whole}.${part}" LABELS "qttest;offscreen" TIMEOUT 120)
endforeach()
find_package(Python3 COMPONENTS Interpreter)
if(Python3_Interpreter_FOUND)
    add_test(NAME hikari_native_gate_windows_declared_skips
        COMMAND "${Python3_EXECUTABLE}" "${PROJECT_SOURCE_DIR}/tools/native-gate/windows/check_declared_skips.py"
            "${PROJECT_SOURCE_DIR}")
    set_tests_properties(hikari_native_gate_windows_declared_skips PROPERTIES LABELS "native-gate" TIMEOUT 60)
endif()
hikari_add_qttest(hikari_ui_file_write_queue_tests SOURCES file_write_queue_tests.cpp LIBRARIES hikari_ui OFFSCREEN_ONLY)
hikari_add_qttest(hikari_ui_workspace_layout_tests SOURCES workspace_layout_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets
    PARTS envelope saving=aSaveBeforeTheSavedLayoutIsRestoredKeepsIt)
target_include_directories(hikari_ui_workspace_layout_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
hikari_add_qttest(hikari_ui_layout_migration_tests SOURCES layout_migration_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets)
target_compile_definitions(hikari_ui_layout_migration_tests PRIVATE
    HIKARI_LAYOUT_FIXTURES="${CMAKE_CURRENT_SOURCE_DIR}/layout-fixtures")
hikari_add_qttest(hikari_ui_shell_windows_tests SOURCES shell_windows_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets Qt6::QuickTest
    PARTS windows windows2=anEditReachesAnotherWindowsToolPanelsOnlyForItsDocument
          windows3=focusingAWindowRetargetsItsHotkeys
          notices=aTaskToastOpensInTheWindowOfItsTabWhileAnotherIsActive
          media=eachWindowShowsItsOwnVideoAndKeepsItWhileAnotherIsActive
          sessions=aSessionReopensEachWindowWithItsTabsAndPlace sessions2=aCrashRestoreReopensEveryWindow
          closing=closingAWindowReviewsOnlyItsTabs
          closing2=exitTakesAKeyInTheHotkeysSettingsAndItQuitsEveryWindow
          closing3=aSessionOpenedLaterShowsTheFirstWindowWithItsFloatingPanels
          moving=aTabDraggedOutOfEveryWindowOpensANewWindowHoldingIt
          moving2=aTabDraggedOutNearAScreenCornerOpensWholeOnThatScreen
          moving3=theMoveCommandsWorkFromTheTabMenuAndTheirHotkeys
          moving4=movingAWindowsLastTabAwayClosesIt)
target_include_directories(hikari_ui_shell_windows_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
target_compile_definitions(hikari_ui_shell_windows_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_shell_windows_tests hikari_media_fixtures hikari_media_helper)
hikari_add_qttest(hikari_ui_tab_layouts_tests SOURCES tab_layouts_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets
    PARTS places switching=switchingTabsSwapsTheirArrangements)
target_compile_definitions(hikari_ui_tab_layouts_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_tab_layouts_tests hikari_media_fixtures hikari_media_helper)
target_include_directories(hikari_ui_tab_layouts_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
hikari_add_qttest(hikari_ui_file_layouts_tests SOURCES file_layouts_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets
    PARTS arrangements refusals=anUnusableFileArrangementFollowsTheNewTabRule
          bounds=aLayoutLargerThanThePanelsIsRefused tree=aLayoutTheEngineCannotReadIsRefused
          positions=aPanelPositionTheEngineCannotReadIsRefused places=aWindowPlaceNoWindowCanHaveIsRefused recovery=aRecoveredCopyKeepsItsArrangement)
target_include_directories(hikari_ui_file_layouts_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
hikari_add_qttest(hikari_ui_translation_preset_tests SOURCES translation_preset_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets
    PARTS modes tabs=tabCrossesFromTheOriginalToTheTranslation grid=anUntranslatedLineNamesPasteAll
          focus=movingTagsFocusRaisesTheLineEditorTab)
target_include_directories(hikari_ui_translation_preset_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
hikari_add_qttest(hikari_ui_typesetting_preset_tests SOURCES typesetting_preset_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets)
hikari_add_qttest(hikari_ui_export_dialog_tests SOURCES export_dialog_tests.cpp
    LIBRARIES hikari_composition hikari_translations KDAB::kddockwidgets)
hikari_add_qttest(hikari_ui_karaoke_preset_tests SOURCES karaoke_preset_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets
    PARTS preset restarts=leavingAfterARestart)
target_compile_definitions(hikari_ui_karaoke_preset_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
target_include_directories(hikari_ui_karaoke_preset_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
add_dependencies(hikari_ui_karaoke_preset_tests hikari_media_helper hikari_media_fixtures)
hikari_add_qttest(hikari_ui_saved_layouts_tests SOURCES saved_layouts_tests.cpp
    LIBRARIES hikari_composition hikari_translations KDAB::kddockwidgets
    PARTS layouts layouts2=theBackupNamesItsLayout kept=unusableLayoutsAreKept)
target_include_directories(hikari_ui_saved_layouts_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
target_compile_definitions(hikari_ui_saved_layouts_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_saved_layouts_tests hikari_media_helper hikari_media_fixtures)
hikari_add_qttest(hikari_ui_line_editor_options_tests SOURCES line_editor_options_tests.cpp LIBRARIES hikari_composition
    PARTS options buttons=tagButtonMovesFollowTheLayoutDirection)
target_include_directories(hikari_ui_line_editor_options_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
hikari_add_qttest(hikari_ui_update_checker_tests SOURCES update_checker_tests.cpp LIBRARIES hikari_composition)
target_include_directories(hikari_ui_update_checker_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
target_link_libraries(hikari_ui_update_checker_tests PRIVATE Hikari::sodium)
hikari_add_qttest(hikari_ui_whats_new_tests SOURCES whats_new_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_whats_new_tests PRIVATE
    HIKARI_GITHUB_RELEASES="${PROJECT_SOURCE_DIR}/tests/fixtures/github-releases/releases.json")
add_executable(hikari_crash_probe crash_probe.cpp)
target_link_libraries(hikari_crash_probe PRIVATE hikari_composition hikari_rust_headers)
hikari_add_qttest(hikari_ui_analytics_tests SOURCES analytics_tests.cpp LIBRARIES hikari_composition)
target_include_directories(hikari_ui_analytics_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
hikari_add_qttest(hikari_ui_discord_presence_tests OFFSCREEN_ONLY SOURCES discord_presence_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_star_prompt_tests OFFSCREEN_ONLY SOURCES star_prompt_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_star_prompt_ui_tests SOURCES star_prompt_ui_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets)
hikari_add_qttest(hikari_ui_launcher_tests SOURCES launcher_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_crash_report_tests SOURCES crash_report_tests.cpp LIBRARIES hikari_composition)
target_include_directories(hikari_ui_crash_report_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
target_compile_definitions(hikari_ui_crash_report_tests PRIVATE HIKARI_CRASH_PROBE="$<TARGET_FILE:hikari_crash_probe>"
    HIKARI_SOURCE_DIR="${PROJECT_SOURCE_DIR}")
add_dependencies(hikari_ui_crash_report_tests hikari_crash_probe)
hikari_add_qttest(hikari_ui_crash_report_session_tests SOURCES crash_report_session_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets Qt6::QuickTest)
target_include_directories(hikari_ui_crash_report_session_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
target_compile_definitions(hikari_ui_crash_report_session_tests PRIVATE HIKARI_VERSION="${HIKARI_VERSION}")
hikari_add_qttest(hikari_ui_analytics_session_tests SOURCES analytics_session_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets Qt6::QuickTest)
target_include_directories(hikari_ui_analytics_session_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
target_compile_definitions(hikari_ui_analytics_session_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_analytics_session_tests hikari_media_helper hikari_media_fixtures hikari_lua_helper
    hikari_automation_stage)
hikari_add_qttest(hikari_ui_api_host_tests SOURCES api_host_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets Qt6::QuickTest)
find_package(Qt6 ${HIKARI_QT_VERSION} EXACT REQUIRED COMPONENTS CorePrivate)
hikari_add_qttest(hikari_ui_agent_panel_tests SOURCES agent_panel_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets Qt6::QuickTest Qt6::CorePrivate ZLIB::ZLIB Hikari::sodium
    PARTS panel proposals=aProposalTakesTheFocusFromThePanelButNotFromTheComposer
          timeline=compactionShowsTheMeterTheDividerTheOfferAndAFailure
          models=theModelButtonNamesTheModelTheNextMessageUses
          popups=theComposerGrowsToSixLinesThenScrollsAndTheTimelineKeepsItsRoom)
target_compile_definitions(hikari_ui_agent_panel_tests PRIVATE
    HIKARI_FAKE_AI_SIDECAR="$<TARGET_FILE:hikari_fake_ai_sidecar>")
add_dependencies(hikari_ui_agent_panel_tests hikari_fake_ai_sidecar)
target_include_directories(hikari_ui_agent_panel_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support"
    "${PROJECT_SOURCE_DIR}/tests/backends")
hikari_add_qttest(hikari_ui_inline_ai_tests SOURCES inline_ai_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets Qt6::QuickTest)
target_compile_definitions(hikari_ui_inline_ai_tests PRIVATE
    HIKARI_FAKE_AI_SIDECAR="$<TARGET_FILE:hikari_fake_ai_sidecar>")
add_dependencies(hikari_ui_inline_ai_tests hikari_fake_ai_sidecar)
hikari_add_gtest(hikari_ui_settings_catalogue_tests SOURCES settings_catalogue_tests.cpp LIBRARIES hikari_ui LABELS ui)
if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
    hikari_add_gtest(hikari_ui_freed_memory_tests SOURCES freed_memory_tests.cpp LIBRARIES hikari_ui LABELS ui)
endif()
target_compile_definitions(hikari_ui_settings_catalogue_tests PRIVATE HIKARI_SOURCE_DIR="${PROJECT_SOURCE_DIR}")
hikari_add_gtest(hikari_ui_ai_features_tests SOURCES ai_features_tests.cpp
    LIBRARIES hikari_composition Qt6::CorePrivate ZLIB::ZLIB Hikari::sodium LABELS ui)
target_include_directories(hikari_ui_ai_features_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/backends"
    "${PROJECT_SOURCE_DIR}/tests/support")
target_compile_definitions(hikari_ui_ai_features_tests PRIVATE
    HIKARI_FAKE_AI_SIDECAR="$<TARGET_FILE:hikari_fake_ai_sidecar>"
    HIKARI_MENU_LEDGER="${CMAKE_CURRENT_SOURCE_DIR}/menu_bar.txt")
add_dependencies(hikari_ui_ai_features_tests hikari_fake_ai_sidecar)
if(HIKARI_AI_SIDECAR)
    hikari_add_qttest(hikari_ui_ai_mcp_review_tests SOURCES ai_mcp_review_tests.cpp
        LIBRARIES hikari_composition KDAB::kddockwidgets Qt6::QuickTest)
    target_compile_definitions(hikari_ui_ai_mcp_review_tests PRIVATE
        HIKARI_AI_RUNTIME_FILE="${HIKARI_AI_RUNTIME_FILE}" HIKARI_AI_BUNDLE_FILE="${HIKARI_AI_BUNDLE_FILE}"
        HIKARI_AI_BUILD_ID="${HIKARI_AI_BUILD_ID}")
    add_dependencies(hikari_ui_ai_mcp_review_tests hikari_ai_sidecar)
endif()
hikari_add_gtest(hikari_ui_model_picker_tests SOURCES model_picker_tests.cpp LIBRARIES hikari_composition LABELS ui)
hikari_add_gtest(hikari_ui_ai_settings_tests SOURCES ai_settings_tests.cpp
    LIBRARIES hikari_composition Qt6::Test Qt6::CorePrivate ZLIB::ZLIB Hikari::sodium LABELS ui)
target_include_directories(hikari_ui_ai_settings_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/backends"
    "${PROJECT_SOURCE_DIR}/tests/support")
target_compile_definitions(hikari_ui_ai_settings_tests PRIVATE
    HIKARI_FAKE_AI_SIDECAR="$<TARGET_FILE:hikari_fake_ai_sidecar>"
    HIKARI_FAKE_AGENT_CLI="$<TARGET_FILE:hikari_fake_agent_cli>" HIKARI_EXE_SUFFIX="${CMAKE_EXECUTABLE_SUFFIX}")
add_dependencies(hikari_ui_ai_settings_tests hikari_fake_ai_sidecar hikari_fake_agent_cli)
hikari_add_qttest(hikari_ui_update_installer_tests SOURCES update_installer_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_plugin_manager_tests SOURCES plugin_manager_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_plugin_manager_tests PRIVATE
    HIKARI_PLUGIN_FIXTURES="${PROJECT_SOURCE_DIR}/tests/plugins/fixtures")
hikari_add_qttest(hikari_ui_plugin_secrets_tests SOURCES plugin_secrets_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_plugin_marketplace_tests SOURCES plugin_marketplace_tests.cpp
    ${PROJECT_SOURCE_DIR}/tests/plugins/test_signer.cpp LIBRARIES hikari_composition Hikari::sodium)
target_include_directories(hikari_ui_plugin_marketplace_tests PRIVATE ${PROJECT_SOURCE_DIR}/tests/plugins)
target_compile_definitions(hikari_ui_plugin_marketplace_tests PRIVATE
    HIKARI_PLUGIN_FIXTURES="${PROJECT_SOURCE_DIR}/tests/plugins/fixtures"
    HIKARI_MINISIGN_FIXTURES="${PROJECT_SOURCE_DIR}/tests/minisign/fixtures")
hikari_add_qttest(hikari_ui_plugin_runtime_tests OFFSCREEN_ONLY SOURCES plugin_runtime_tests.cpp LIBRARIES hikari_composition hikari_translations)
target_compile_definitions(hikari_ui_plugin_runtime_tests PRIVATE HIKARI_PLUGIN_HELPER="$<TARGET_FILE:hikari_plugin_helper>"
    HIKARI_PLUGIN_EXAMPLES="${PROJECT_SOURCE_DIR}/docs/examples")
add_dependencies(hikari_ui_plugin_runtime_tests hikari_plugin_helper hikari_plugin_test_program)
target_compile_definitions(hikari_ui_plugin_runtime_tests PRIVATE HIKARI_TEST_PROGRAM="$<TARGET_FILE:hikari_plugin_test_program>")
hikari_add_qttest(hikari_ui_plugin_test_harness_tests OFFSCREEN_ONLY SOURCES plugin_test_harness_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_plugin_test_harness_tests PRIVATE
    HIKARI_HARNESS_FIXTURES="${CMAKE_CURRENT_SOURCE_DIR}/fixtures/plugin-harness")
add_dependencies(hikari_ui_plugin_test_harness_tests hikari_plugin_helper)
add_test(NAME hikari_plugin_test_harness_cli
    COMMAND hikarisub --test-plugin "${CMAKE_CURRENT_SOURCE_DIR}/fixtures/plugin-harness/plugin"
            "${CMAKE_CURRENT_SOURCE_DIR}/fixtures/plugin-harness/pass.jsonl"
            --document "${CMAKE_CURRENT_SOURCE_DIR}/fixtures/plugin-harness/episode.ass")
set_tests_properties(hikari_plugin_test_harness_cli PROPERTIES LABELS "ui;plugins" TIMEOUT 120)
hikari_add_qttest(hikari_ui_plugin_programs_tests SOURCES plugin_programs_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_plugin_programs_tests PRIVATE HIKARI_TEST_PROGRAM="$<TARGET_FILE:hikari_plugin_test_program>")
add_dependencies(hikari_ui_plugin_programs_tests hikari_plugin_test_program)
hikari_add_qttest(hikari_ui_program_plugin_tests SOURCES program_plugin_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_program_plugin_tests PRIVATE HIKARI_TEST_PROGRAM="$<TARGET_FILE:hikari_plugin_test_program>")
add_dependencies(hikari_ui_program_plugin_tests hikari_plugin_test_program)
hikari_add_qttest(hikari_ui_language_servers_tests OFFSCREEN_ONLY SOURCES language_servers_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_language_servers_tests PRIVATE HIKARI_TEST_PROGRAM="$<TARGET_FILE:hikari_plugin_test_program>")
add_dependencies(hikari_ui_language_servers_tests hikari_plugin_test_program)
if(HIKARI_BUN)
    set(_hikari_word_count_dir "${PROJECT_SOURCE_DIR}/docs/examples/word-count")
    set(_hikari_sidecar_modules "${PROJECT_SOURCE_DIR}/src/ai-sidecar/node_modules")
    add_test(NAME hikari_word_count_sample_types
        COMMAND "${HIKARI_BUN}" "${CMAKE_CURRENT_SOURCE_DIR}/word_count_types.ts" "${_hikari_sidecar_modules}/typescript/bin/tsc"
            "${_hikari_word_count_dir}/tsconfig.json" "${_hikari_sidecar_modules}/@types")
    set_tests_properties(hikari_word_count_sample_types PROPERTIES LABELS ai-sidecar TIMEOUT 120 SKIP_RETURN_CODE 77)
    if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
        set(_hikari_word_count "${CMAKE_CURRENT_BINARY_DIR}/word-count/word-count")
        add_test(NAME hikari_word_count_sample_build
            COMMAND "${HIKARI_BUN}" build --compile "${_hikari_word_count_dir}/src/main.ts" --outfile "${_hikari_word_count}")
        set_tests_properties(hikari_word_count_sample_build PROPERTIES LABELS ai-sidecar TIMEOUT 120)
        target_compile_definitions(hikari_ui_program_plugin_tests PRIVATE HIKARI_WORD_COUNT="${_hikari_word_count}")
        foreach(_hikari_variant IN ITEMS hikari_ui_program_plugin_tests.offscreen hikari_ui_program_plugin_tests.xvfb)
            if(TEST ${_hikari_variant})
                set_tests_properties(${_hikari_variant} PROPERTIES DEPENDS hikari_word_count_sample_build)
            endif()
        endforeach()
    endif()
endif()
hikari_add_qttest(hikari_ui_plugin_program_downloads_tests SOURCES plugin_program_downloads_tests.cpp
    LIBRARIES hikari_composition Qt6::CorePrivate ZLIB::ZLIB)
hikari_add_qttest(hikari_ui_plugin_qml_panels_tests OFFSCREEN_ONLY SOURCES plugin_qml_panels_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_plugin_qml_panels_tests PRIVATE HIKARI_PLUGIN_HELPER="$<TARGET_FILE:hikari_plugin_helper>"
    HIKARI_PLUGIN_FIXTURES="${PROJECT_SOURCE_DIR}/tests/plugins/fixtures")
add_dependencies(hikari_ui_plugin_qml_panels_tests hikari_plugin_helper)
hikari_add_qttest(hikari_ui_plugin_network_tests OFFSCREEN_ONLY SOURCES plugin_network_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_update_apply_tests SOURCES update_apply_tests.cpp LIBRARIES hikari_composition)
# For the compiler and moc alike: moc gets no _WIN32 under MSVC.
target_compile_definitions(hikari_ui_update_apply_tests PRIVATE HIKARI_UPDATE_APPLY_WINDOWS_TESTS=$<BOOL:${WIN32}>)
if(WIN32)
    add_executable(hikari_setup_mutex_helper setup_mutex_helper.cpp)
    target_compile_definitions(hikari_ui_update_apply_tests PRIVATE
        HIKARI_SETUP_MUTEX_HELPER="$<TARGET_FILE:hikari_setup_mutex_helper>")
    add_dependencies(hikari_ui_update_apply_tests hikari_setup_mutex_helper)
endif()
hikari_add_qttest(hikari_ui_spelling_tests SOURCES spelling_ui_tests.cpp LIBRARIES hikari_ui)
target_include_directories(hikari_ui_spelling_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
target_include_directories(hikari_ui_shell_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
hikari_add_qttest(hikari_ui_settings_store_tests SOURCES settings_store_tests.cpp
                  LIBRARIES hikari_ui $<$<PLATFORM_ID:Windows>:Rstrtmgr>)
hikari_add_qttest(hikari_ui_preset_tiers_tests SOURCES preset_tiers_tests.cpp LIBRARIES hikari_ui)
hikari_add_qttest(hikari_ui_shell_menu_placement_tests SOURCES shell_menu_placement_tests.cpp LIBRARIES hikari_ui)
hikari_add_qttest(hikari_ui_project_file_tests SOURCES project_file_tests.cpp LIBRARIES hikari_ui)
hikari_add_qttest(hikari_ui_explorer_model_tests SOURCES explorer_model_tests.cpp LIBRARIES hikari_ui)
hikari_add_qttest(hikari_ui_quick_pick_model_tests SOURCES quick_pick_model_tests.cpp LIBRARIES hikari_ui)
hikari_add_qttest(hikari_ui_list_files_tests SOURCES list_files_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_list_files_tests PRIVATE
    HIKARI_LIST_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/list-files"
    HIKARI_FONT_CATALOG_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/font-catalogs")
hikari_add_qttest(hikari_ui_settings_import_tests SOURCES settings_import_ui_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_settings_apply_tests SOURCES settings_apply_tests.cpp LIBRARIES hikari_composition)
hikari_add_spix_test(hikari_ui_shortcuts_workflow SOURCES shortcuts_workflow.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_session_tabs_tests SOURCES session_tabs_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_session_tabs_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures"
    HIKARI_SESSION_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/sessions")
add_dependencies(hikari_ui_session_tabs_tests hikari_media_fixtures hikari_media_helper)
target_include_directories(hikari_ui_session_tabs_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
hikari_add_qttest(hikari_ui_playing_frame_tests SOURCES playing_frame_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_playing_frame_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_playing_frame_tests hikari_media_fixtures hikari_media_helper)
hikari_add_qttest(hikari_ui_overlay_drag_tests SOURCES overlay_drag_tests.cpp LIBRARIES hikari_composition Qt6::GuiPrivate)
target_compile_definitions(hikari_ui_overlay_drag_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_overlay_drag_tests hikari_media_fixtures hikari_media_helper)
hikari_add_spix_test(hikari_ui_tabs_workflow SOURCES tabs_workflow.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_tab_menu_tests SOURCES tab_menu_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_tab_menu_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_tab_menu_tests hikari_media_fixtures hikari_media_helper)
foreach(mode offscreen xvfb native)
    if(TEST hikari_ui_tab_menu_tests.${mode})
        set_tests_properties(hikari_ui_tab_menu_tests.${mode} PROPERTIES TIMEOUT 300)
    endif()
endforeach()
hikari_add_qttest(hikari_ui_side_bars_shell_tests SOURCES side_bars_shell_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_side_bars_shell_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_side_bars_shell_tests hikari_media_fixtures hikari_media_helper)
foreach(mode offscreen xvfb)
    if(TEST hikari_ui_side_bars_shell_tests.${mode})
        set_tests_properties(hikari_ui_side_bars_shell_tests.${mode} PROPERTIES TIMEOUT 300)
    endif()
endforeach()
# Qt splits the platform string at each ":", so a Windows drive path cannot follow configfile=.
foreach(screen screen-2560x1440.json screen-1280x800.json)
    configure_file(${screen} ${CMAKE_CURRENT_BINARY_DIR}/${screen} COPYONLY)
endforeach()
hikari_qttest_output(side_bars_screen2560_output hikari_ui_side_bars_shell_tests.screen2560)
hikari_qttest_output(side_bars_screen1280_output hikari_ui_side_bars_shell_tests.screen1280)
add_test(NAME hikari_ui_side_bars_shell_tests.screen2560
    COMMAND $<TARGET_FILE:hikari_ui_side_bars_shell_tests> theShippedMiddleKeepsItsAudioAndEditorControls
            swapPutsTheAiSideBarOnTheOtherEdge f6GoesFromTheLeftSideBarThroughTheMiddleToTheRight
            aNarrowWindowShrinksTheSideBarsBeforeTheMiddle draggingTheInnerEdgeResizesTheSideBar
            ${side_bars_screen2560_output})
set_tests_properties(hikari_ui_side_bars_shell_tests.screen2560 PROPERTIES
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=screen-2560x1440.json" WORKING_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}"
    LABELS "qttest;offscreen" TIMEOUT 300 RESOURCE_LOCK hikari_ui_side_bars_shell_tests)
add_test(NAME hikari_ui_side_bars_shell_tests.screen1280
    COMMAND $<TARGET_FILE:hikari_ui_side_bars_shell_tests> aScreenTooNarrowForBothShowsOneSideBarAtATime
            ${side_bars_screen1280_output})
set_tests_properties(hikari_ui_side_bars_shell_tests.screen1280 PROPERTIES
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=screen-1280x800.json" WORKING_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}"
    LABELS "qttest;offscreen" TIMEOUT 300 RESOURCE_LOCK hikari_ui_side_bars_shell_tests)
hikari_add_qttest(hikari_ui_single_instance_tests SOURCES single_instance_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_user_folder_tests SOURCES user_folder_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_forwarded_launches_tests SOURCES forwarded_launches_tests.cpp LIBRARIES hikari_composition
    PARTS links tabs=tabsWithSomethingOfTheirOwnKeepIt)
target_compile_definitions(hikari_ui_forwarded_launches_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures"
    HIKARI_PLUGIN_FIXTURES="${PROJECT_SOURCE_DIR}/tests/plugins/fixtures")
target_include_directories(hikari_ui_forwarded_launches_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
add_dependencies(hikari_ui_forwarded_launches_tests hikari_media_fixtures hikari_media_helper)
hikari_add_qttest(hikari_ui_release_screenshots_tests SOURCES release_screenshots_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_release_screenshots_tests PRIVATE HIKARI_HARPER_LS="${HIKARI_HARPER_LS}"
    HIKARI_FAKE_AI_SIDECAR="$<TARGET_FILE:hikari_fake_ai_sidecar>"
    HIKARI_EN_CATALOG="${CMAKE_BINARY_DIR}/i18n/qm/hikarisub_en.qm"
    HIKARI_PLUGIN_HELPER="$<TARGET_FILE:hikari_plugin_helper>" HIKARI_PLUGIN_EXAMPLES="${PROJECT_SOURCE_DIR}/docs/examples")
add_dependencies(hikari_ui_release_screenshots_tests hikari_fake_ai_sidecar hikari_lrelease hikari_plugin_helper)
hikari_add_qttest(hikari_ui_explorer_panel_tests SOURCES explorer_panel_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets)
target_compile_definitions(hikari_ui_explorer_panel_tests PRIVATE
    HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_explorer_panel_tests hikari_media_helper hikari_media_fixtures)
set_tests_properties(hikari_ui_explorer_panel_tests.offscreen PROPERTIES TIMEOUT 300)
hikari_add_qttest(hikari_ui_quick_open_tests SOURCES quick_open_tests.cpp
    LIBRARIES hikari_composition KDAB::kddockwidgets)
hikari_add_qttest(hikari_ui_plugin_popups_tests OFFSCREEN_ONLY SOURCES plugin_popups_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_project_windows_tests SOURCES project_windows_tests.cpp LIBRARIES hikari_composition Qt6::QuickTest
    PARTS skills spelling=eachWindowSpellsWithItsProjectsDictionary trust=aNamedKeyNobodyHasAsksNoTrust)
if(TARGET hikari_ui_project_windows_tests AND NOT WIN32)
    add_test(NAME hikari_ui_project_windows_tests.screen1366
        COMMAND $<TARGET_FILE:hikari_ui_project_windows_tests> styleCatalogueShowsItsNamesWithAProject)
    set_tests_properties(hikari_ui_project_windows_tests.screen1366 PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=${CMAKE_CURRENT_SOURCE_DIR}/screen-1366x768.json;HIKARI_TEST_ARTIFACT_DIR=${CMAKE_CURRENT_BINARY_DIR}/artifacts/style-catalogue"
        LABELS "qttest;offscreen" TIMEOUT 120)
endif()
target_include_directories(hikari_ui_project_windows_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
target_compile_definitions(hikari_ui_project_windows_tests PRIVATE
    HIKARI_ATTACHMENT_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/attachments"
    HIKARI_AI_SKILLS_SOURCE="${PROJECT_SOURCE_DIR}/src/ai-sidecar/skills")
hikari_add_qttest(hikari_ui_desktop_handoff_tests SOURCES desktop_handoff_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_user_guide_tests SOURCES user_guide_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_user_guide_tests PRIVATE HIKARI_UI_SOURCE_DIR="${PROJECT_SOURCE_DIR}/src/ui")
hikari_add_qttest(hikari_ui_docs_export_tests SOURCES docs_export_tests.cpp LIBRARIES hikari_composition)
target_compile_definitions(hikari_ui_docs_export_tests PRIVATE HIKARI_PROGRAM="$<TARGET_FILE:hikarisub>"
    HIKARI_VERSION="${HIKARI_VERSION}")
add_dependencies(hikari_ui_docs_export_tests hikarisub)
target_include_directories(hikari_ui_docs_export_tests PRIVATE "${PROJECT_SOURCE_DIR}/tests/support")
hikari_add_qttest(hikari_ui_comparison_tests SOURCES comparison_tests.cpp LIBRARIES hikari_composition)
hikari_add_qttest(hikari_ui_reference_tests SOURCES reference_tests.cpp LIBRARIES hikari_composition)
hikari_add_spix_test(hikari_ui_reference_workflow SOURCES reference_workflow.cpp LIBRARIES hikari_composition)
hikari_add_spix_test(hikari_ui_visual_tools_workflow SOURCES visual_tools_workflow.cpp LIBRARIES hikari_composition
    DEFINITIONS HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>"
                HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_visual_tools_workflow hikari_media_helper hikari_media_fixtures)
hikari_add_spix_test(hikari_ui_visual_position_workflow SOURCES visual_position_workflow.cpp LIBRARIES hikari_composition
    DEFINITIONS HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>"
                HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_visual_position_workflow hikari_media_helper hikari_media_fixtures)
hikari_add_spix_test(hikari_ui_visual_clips_workflow SOURCES visual_clips_workflow.cpp LIBRARIES hikari_composition
    DEFINITIONS HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>"
                HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_visual_clips_workflow hikari_media_helper hikari_media_fixtures)
hikari_add_qttest(hikari_ui_icon_tests SOURCES icon_tests.cpp LIBRARIES hikari_ui hikari_uiplugin Qt6::Svg Qt6::QuickControls2
    OFFSCREEN_ONLY)
target_compile_definitions(hikari_ui_icon_tests PRIVATE
    HIKARI_ICON_DIR="${PROJECT_SOURCE_DIR}/src/ui/icons"
    HIKARI_UI_SOURCE_DIR="${PROJECT_SOURCE_DIR}/src/ui")
hikari_add_qttest(hikari_ui_cited_answer_tests SOURCES cited_answer_tests.cpp LIBRARIES hikari_ui OFFSCREEN_ONLY)
hikari_add_qttest(hikari_ui_search_suggestions_tests SOURCES search_suggestions_tests.cpp
    LIBRARIES hikari_ui hikari_uiplugin Qt6::QuickControls2)
target_compile_definitions(hikari_ui_search_suggestions_tests PRIVATE
    HIKARI_SEARCH_SUGGESTIONS_FIXTURE="${PROJECT_SOURCE_DIR}/tests/fixtures/gemini_search_suggestions.html")
hikari_add_qttest(hikari_ui_theme_tests SOURCES theme_tests.cpp LIBRARIES hikari_ui hikari_uiplugin Qt6::QuickControls2 OFFSCREEN_ONLY)
if(UNIX AND NOT APPLE)
    target_link_libraries(hikari_ui_theme_tests PRIVATE Qt6::DBus)
    target_compile_definitions(hikari_ui_theme_tests PRIVATE HIKARI_COLOUR_SCHEME_PORTAL)
endif()
hikari_add_qttest(hikari_ui_title_bar_tests SOURCES title_bar_tests.cpp
    LIBRARIES hikari_ui hikari_uiplugin Qt6::QuickControls2)
if(WIN32)
    add_test(NAME hikari_ui_title_bar_tests.windows
        COMMAND $<TARGET_FILE:hikari_ui_title_bar_tests> windowsTitleBarFollowsTheTheme
            -o "${CMAKE_BINARY_DIR}/qttest-hikari_ui_title_bar_tests-windows.txt,txt" -o "-,txt")
    set_tests_properties(hikari_ui_title_bar_tests.windows PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=windows" LABELS "qttest;windows" TIMEOUT 120)
endif()
hikari_add_qttest(hikari_ui_window_frame_tests SOURCES window_frame_tests.cpp LIBRARIES hikari_ui)
if(WIN32)
    add_test(NAME hikari_ui_window_frame_tests.windows
        COMMAND $<TARGET_FILE:hikari_ui_window_frame_tests> windowsRestoreLeavesAWindowAsBigAsItsScreenWindowed
            -o "${CMAKE_BINARY_DIR}/qttest-hikari_ui_window_frame_tests-windows.txt,txt" -o "-,txt")
    set_tests_properties(hikari_ui_window_frame_tests.windows PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=windows" LABELS "qttest;windows" TIMEOUT 120)
endif()
hikari_add_qttest(hikari_ui_dialog_frame_tests SOURCES dialog_frame_tests.cpp
    LIBRARIES hikari_ui hikari_uiplugin Qt6::QuickControls2)
hikari_add_qttest(hikari_ui_association_offer_tests SOURCES association_offer_tests.cpp
    LIBRARIES hikari_ui hikari_uiplugin Qt6::QuickControls2 Qt6::QuickTest)
hikari_add_qttest(hikari_ui_home_page_tests SOURCES home_page_tests.cpp
    LIBRARIES hikari_ui hikari_uiplugin Qt6::QuickControls2 Qt6::QuickTest)
target_compile_definitions(hikari_ui_home_page_tests PRIVATE HIKARI_WHATS_NEW_DIR="${PROJECT_SOURCE_DIR}/src/ui/whats-new"
    HIKARI_EN_CATALOG="${CMAKE_BINARY_DIR}/i18n/qm/hikarisub_en.qm")
add_dependencies(hikari_ui_home_page_tests hikari_lrelease)
hikari_add_qttest(hikari_ui_popup_kit_tests SOURCES popup_kit_tests.cpp
    LIBRARIES hikari_ui hikari_uiplugin Qt6::QuickControls2 Qt6::QuickTest)
hikari_add_qttest(hikari_ui_qml_engine_tests SOURCES qml_engine_tests.cpp LIBRARIES hikari_composition)
foreach(scale 150 200)
    math(EXPR whole "${scale} / 100")
    math(EXPR part "${scale} % 100")
    hikari_qttest_output(output hikari_ui_icon_tests.scale${scale})
    add_test(NAME hikari_ui_icon_tests.scale${scale}
        COMMAND $<TARGET_FILE:hikari_ui_icon_tests> contactSheets iconsFollowTheThemeLive mirroredIconsPaintFlipped
            imageSourcedControlsDrawTheSet ${output})
    set_tests_properties(hikari_ui_icon_tests.scale${scale} PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen;QT_SCALE_FACTOR=${whole}.${part}" LABELS "qttest;offscreen" TIMEOUT 120)
endforeach()
hikari_qttest_output(output hikari_ui_icon_tests.pages)
add_test(NAME hikari_ui_icon_tests.pages COMMAND $<TARGET_FILE:hikari_ui_icon_tests> contactSheets ${output})
set_tests_properties(hikari_ui_icon_tests.pages PROPERTIES
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen;HIKARI_ICON_SHEET_PAGE_ROWS=3;HIKARI_ICON_SHEET_DIR=${CMAKE_BINARY_DIR}/icon-sheet-pages"
    LABELS "qttest;offscreen" TIMEOUT 120)
hikari_add_spix_test(hikari_ui_video_timing_workflow SOURCES video_timing_workflow.cpp LIBRARIES hikari_composition
    DEFINITIONS HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>"
                HIKARI_MEDIA_FIXTURES="${CMAKE_BINARY_DIR}/tests/backends/media-fixtures")
add_dependencies(hikari_ui_video_timing_workflow hikari_media_helper hikari_media_fixtures)
hikari_add_qttest(hikari_ui_colour_picker_tests SOURCES colour_picker_tests.cpp LIBRARIES hikari_ui)
hikari_add_qttest(hikari_ui_font_faces_tests SOURCES font_faces_tests.cpp LIBRARIES hikari_ui)
hikari_add_qttest(hikari_ui_font_family_filter_tests SOURCES font_family_filter_tests.cpp LIBRARIES hikari_ui)
target_compile_definitions(hikari_ui_font_faces_tests PRIVATE
    HIKARI_SYMBOL_FONT="${PROJECT_SOURCE_DIR}/tests/fixtures/libass-fork/forktest-symf020.ttf"
    HIKARI_NO_LETTERS_FONT="${PROJECT_SOURCE_DIR}/tests/fixtures/libass-fork/forktest-arabic.ttf")
hikari_add_qttest(hikari_ui_language_tests SOURCES language_tests.cpp LIBRARIES hikari_composition hikari_translations)
target_compile_definitions(hikari_ui_language_tests PRIVATE HIKARI_SOURCE_DIR="${PROJECT_SOURCE_DIR}"
    HIKARI_LUA_FIXTURES="${PROJECT_SOURCE_DIR}/tests/backends/lua-fixtures")
add_dependencies(hikari_ui_language_tests hikari_lua_helper hikari_automation_stage)
find_package(Qt6 ${HIKARI_QT_VERSION} EXACT REQUIRED COMPONENTS LinguistTools)
qt_add_lrelease(TS_FILES ${CMAKE_CURRENT_SOURCE_DIR}/language-fixtures/hikarisub_pl.ts
    ${CMAKE_CURRENT_SOURCE_DIR}/language-fixtures/qt_pl.ts
    QM_OUTPUT_DIRECTORY language-fixtures LRELEASE_TARGET hikari_ui_language_fixtures NO_GLOBAL_TARGET OPTIONS -silent)
add_dependencies(hikari_ui_language_tests hikari_ui_language_fixtures)
target_compile_definitions(hikari_ui_language_tests PRIVATE
    HIKARI_LANGUAGE_FIXTURES="${CMAKE_CURRENT_BINARY_DIR}/language-fixtures")
foreach(mode offscreen xvfb)
    if(TEST hikari_ui_language_tests.${mode})
        set_tests_properties(hikari_ui_language_tests.${mode} PROPERTIES TIMEOUT 300)
    endif()
endforeach()

hikari_add_qttest(hikari_ui_contrast_tests SOURCES contrast_tests.cpp LIBRARIES hikari_composition)
foreach(mode offscreen xvfb native)
    if(TEST hikari_ui_contrast_tests.${mode})
        set_tests_properties(hikari_ui_contrast_tests.${mode} PROPERTIES TIMEOUT 600)
    endif()
endforeach()

get_directory_property(hikari_ui_test_targets BUILDSYSTEM_TARGETS)
foreach(target IN LISTS hikari_ui_test_targets)
    get_target_property(type ${target} TYPE)
    if(type STREQUAL "EXECUTABLE")
        target_link_libraries(${target} PRIVATE hikari_ui_test_environment hikari_test_url_recorder)
        get_target_property(libraries ${target} LINK_LIBRARIES)
        if("hikari_composition" IN_LIST libraries OR "hikari_backends" IN_LIST libraries)
            target_link_libraries(${target} PRIVATE hikari_test_desktop_routes)
        endif()
    endif()
endforeach()
