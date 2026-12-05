add_library(hikari_composition STATIC composition.cpp application.cpp include/hikari/app/application.h
    main_incubation.cpp include/hikari/app/main_incubation.h
    application_tabs.cpp
    session_json.cpp include/hikari/app/session_json.h
    project_windows.cpp include/hikari/app/project_windows.h window_settings.cpp include/hikari/app/window_settings.h
    application_projects.cpp
    application_project_keys.cpp
    application_comparison.cpp
    application_video.cpp
    application_timecodes.cpp
    application_attachments.cpp
    application_encodings.cpp
    application_reference.cpp
    application_tab_menu.cpp
    application_tab_moves.cpp
    application_window_media.cpp
    application_karaoke.cpp
    application_export.cpp
    application_formats.cpp
    automation_shell.cpp include/hikari/app/automation_shell.h
    lua_export_filters.cpp include/hikari/app/lua_export_filters.h
    script_packages.cpp include/hikari/app/script_packages.h
    automation_hotkeys_controller.cpp include/hikari/app/automation_hotkeys_controller.h
    hotkeys_controller.cpp include/hikari/app/hotkeys_controller.h
    update_checker.cpp include/hikari/app/update_checker.h
    update_installer.cpp include/hikari/app/update_installer.h
    update_apply.cpp include/hikari/app/update_apply.h
    whats_new.cpp include/hikari/app/whats_new.h
    qt_workarounds.cpp include/hikari/app/qt_workarounds.h
    package_kind.cpp include/hikari/app/package_kind.h
    user_folder.cpp include/hikari/app/user_folder.h
    automation_reset.cpp include/hikari/app/automation_reset.h
    automation_reset_notice.cpp include/hikari/app/automation_reset_notice.h
    style_manager_controller.cpp include/hikari/app/style_manager_controller.h
    kanji_timer_controller.cpp include/hikari/app/kanji_timer_controller.h
    align_to_video_controller.cpp include/hikari/app/align_to_video_controller.h
    resolution_preview.cpp include/hikari/app/resolution_preview.h
    video_analysis_controller.cpp include/hikari/app/video_analysis_controller.h
    lyrics_import_controller.cpp include/hikari/app/lyrics_import_controller.h
    text_import_controller.cpp include/hikari/app/text_import_controller.h
    qc_notes_controller.cpp include/hikari/app/qc_notes_controller.h
    problems_controller.cpp include/hikari/app/problems_controller.h
    reading_problems.cpp include/hikari/app/reading_problems.h
    effects_problems.cpp include/hikari/app/effects_problems.h
    language_providers.cpp include/hikari/app/language_providers.h
    language_servers.cpp include/hikari/app/language_servers.h
    local_only_network.cpp include/hikari/app/local_only_network.h
    api_host.cpp include/hikari/app/api_host.h
    ai_karaoke.cpp include/hikari/app/ai_karaoke.h
    ai_plugins.cpp include/hikari/app/ai_plugins.h
    ai_scripts.cpp include/hikari/app/ai_scripts.h
    ai_features.cpp include/hikari/app/ai_features.h ai_mcp.cpp include/hikari/app/ai_mcp.h ai_mcp_servers.cpp include/hikari/app/ai_mcp_servers.h
    ai_settings.cpp include/hikari/app/ai_settings.h ai_acp_settings.cpp include/hikari/app/ai_acp_settings.h
    skills_settings.cpp include/hikari/app/skills_settings.h
    review_controller.cpp include/hikari/app/review_controller.h agent_controller.cpp include/hikari/app/agent_controller.h model_picker.cpp include/hikari/app/model_picker.h
    inline_ai_controller.cpp include/hikari/app/inline_ai_controller.h
    plugin_manager.cpp include/hikari/app/plugin_manager.h plugin_secrets.cpp include/hikari/app/plugin_secrets.h
    plugin_marketplace.cpp include/hikari/app/plugin_marketplace.h plugin_runtime.cpp include/hikari/app/plugin_runtime.h plugin_test_harness.cpp include/hikari/app/plugin_test_harness.h
    plugin_programs.cpp include/hikari/app/plugin_programs.h
    plugin_program_downloads.cpp include/hikari/app/plugin_program_downloads.h
    plugin_files.cpp include/hikari/app/plugin_files.h plugin_network.cpp include/hikari/app/plugin_network.h
    plugin_nodes.cpp include/hikari/app/plugin_nodes.h
    plugin_content.cpp include/hikari/app/plugin_content.h plugin_themes.cpp include/hikari/app/plugin_themes.h
    plugin_ui.cpp include/hikari/app/plugin_ui.h plugin_popups.cpp include/hikari/app/plugin_popups.h plugin_qml_panels.cpp plugin_panel_api.cpp include/hikari/app/plugin_panel_api.h
    plugin_variant.h)
set_target_properties(hikari_composition PROPERTIES AUTOMOC ON)
target_include_directories(hikari_composition PUBLIC include)
target_link_libraries(hikari_composition PUBLIC hikari_ui hikari_uiplugin hikari_ui_plugin_apiplugin hikari_backends hikari_ai hikari_plugins hikari_api
    hikari_application hikari_core Qt6::Gui Qt6::Qml Qt6::Quick Qt6::Network)
target_link_libraries(hikari_composition PUBLIC hikari_app_rs PRIVATE hikari_rust_headers)
# QZipWriter and QZipReader are private Qt API.
find_package(Qt6 ${HIKARI_QT_VERSION} EXACT REQUIRED COMPONENTS CorePrivate)
target_link_libraries(hikari_composition PRIVATE Qt6::CorePrivate)
target_compile_definitions(hikari_composition PRIVATE HIKARI_BUILD_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>"
    HIKARI_BUILD_LUA_HELPER="$<TARGET_FILE:hikari_lua_helper>"
    HIKARI_BUILD_PLUGIN_HELPER="$<TARGET_FILE:hikari_plugin_helper>" HIKARI_BUILD_AUTOMATION="${HIKARI_AUTOMATION_ROOT}"
    HIKARI_BUILD_HARPER_LS="${HIKARI_HARPER_LS}" HIKARI_HARPER_VERSION="${HIKARI_HARPER_VERSION}"
    HIKARI_BUILD_UNIDIC="${HIKARI_UNIDIC_DIR}"
    HIKARI_VERSION="${HIKARI_VERSION}" HIKARI_AI_BUILD_ID="${HIKARI_AI_BUILD_ID}")
add_dependencies(hikari_composition hikari_media_helper hikari_lua_helper hikari_plugin_helper hikari_automation_stage)
if(WIN32)
    add_dependencies(hikari_composition hikarisub_confine)
endif()
if(HIKARI_AI_LOCAL_SIDECAR)
    target_compile_definitions(hikari_composition PRIVATE HIKARI_AI_LOCAL_RUNTIME="${HIKARI_AI_RUNTIME_FILE}"
        HIKARI_AI_LOCAL_BUNDLE="${HIKARI_AI_BUNDLE_FILE}")
    add_dependencies(hikari_composition hikari_ai_sidecar)
endif()
option(HIKARI_AUTOMATION_RESET "Reset the user automation folder once, from kAutomationResetVersion on (release packages)" OFF)
if(HIKARI_AUTOMATION_RESET)
    target_compile_definitions(hikari_composition PRIVATE HIKARI_AUTOMATION_RESET)
endif()
option(HIKARI_UPDATE_TEST_FEED "Read the update feed and package kind from the environment (test builds only)" OFF)
if(HIKARI_UPDATE_TEST_FEED)
    target_compile_definitions(hikari_composition PRIVATE HIKARI_UPDATE_TEST_FEED)
endif()
if(WIN32)
    target_link_libraries(hikari_composition PRIVATE shell32 winhttp bcrypt crypt32 advapi32)
endif()
hikari_module(hikari_composition ALLOW hikari_ui hikari_ui_resources_1 hikari_composition_resources_1 hikari_uiplugin hikari_backends hikari_ai
    hikari_plugins hikari_api hikari_application hikari_core hikari_app_rs hikari_rust_headers "Qt6::*" "hikari_ui*")

file(GLOB_RECURSE _hikari_builtin_skills CONFIGURE_DEPENDS RELATIVE "${PROJECT_SOURCE_DIR}/src/ai-sidecar/skills"
    "${PROJECT_SOURCE_DIR}/src/ai-sidecar/skills/*")
list(TRANSFORM _hikari_builtin_skills PREPEND "${PROJECT_SOURCE_DIR}/src/ai-sidecar/skills/")
qt_add_resources(hikari_composition hikari_builtin_skills PREFIX "/hikari/ai-skills"
    BASE "${PROJECT_SOURCE_DIR}/src/ai-sidecar/skills" FILES ${_hikari_builtin_skills})

target_sources(hikari_composition PRIVATE startup_look.cpp include/hikari/app/startup_look.h
    include/hikari/app/launcher.h)
if(WIN32)
    add_library(hikarisub_app SHARED windows/app_library.cpp)
    target_link_libraries(hikarisub_app PRIVATE hikari_composition hikari_translations)
    set_target_properties(hikarisub_app PROPERTIES OUTPUT_NAME HikariSubApp)
    hikari_module(hikarisub_app ALLOW hikari_composition hikari_translations "Qt6::*")
    add_executable(hikarisub WIN32 windows/launcher.cpp)
    target_include_directories(hikarisub PRIVATE include ../application/include windows)
    target_compile_definitions(hikarisub PRIVATE UNICODE _UNICODE "HIKARI_VERSION_W=L\"${HIKARI_VERSION}\"")
    target_link_libraries(hikarisub PRIVATE dwmapi windowscodecs ole32)
    add_dependencies(hikarisub hikarisub_app)
else()
    qt_add_executable(hikarisub main.cpp)
    target_link_libraries(hikarisub PRIVATE hikari_composition hikari_translations)
    hikari_module(hikarisub ALLOW hikari_composition hikari_translations "Qt6::*")
endif()
option(HIKARI_QML_HOT_RELOAD "Development only: QML debugging and the hikarisub_qmlpreview target" OFF)
if(HIKARI_QML_HOT_RELOAD)
    target_compile_definitions(hikari_composition PRIVATE QT_QML_DEBUG)
    find_program(HIKARI_QMLPREVIEW qmlpreview HINTS "${QT6_INSTALL_PREFIX}/${QT6_INSTALL_BINS}" NO_DEFAULT_PATH REQUIRED)
    # Qt makes <exe>_qmlpreview only for the executable that owns the QML module; ours live in libraries.
    set(hikari_qrc_args)
    foreach(module hikari_ui hikari_ui_style)
        list(APPEND hikari_qrc_args "$<LIST:TRANSFORM,$<TARGET_PROPERTY:${module},_qt_generated_qrc_files>,PREPEND,--resource=>")
    endforeach()
    add_custom_target(hikarisub_qmlpreview
        COMMAND "${HIKARI_QMLPREVIEW}" --interactive ${hikari_qrc_args} "$<TARGET_FILE:hikarisub>"
        COMMAND_EXPAND_LISTS
        DEPENDS hikarisub
        USES_TERMINAL)
endif()
target_sources(hikari_composition PRIVATE docs_export.cpp include/hikari/app/docs_export.h)
set_source_files_properties(docs_export.cpp PROPERTIES COMPILE_DEFINITIONS "HIKARI_COMMIT=\"${HIKARI_COMMIT}\"")
set(HIKARI_POSTHOG_KEY "" CACHE STRING "PostHog project key for anonymous usage data (release builds only)")
target_sources(hikari_composition PRIVATE analytics.cpp analytics_key.cpp include/hikari/app/analytics.h
    crash_record.cpp include/hikari/app/crash_record.h
    crash_report.cpp include/hikari/app/crash_report.h
    crash_reports.cpp include/hikari/app/crash_reports.h
    hang_watchdog.cpp include/hikari/app/hang_watchdog.h)
set_source_files_properties(analytics_key.cpp PROPERTIES COMPILE_DEFINITIONS "HIKARI_POSTHOG_KEY=\"${HIKARI_POSTHOG_KEY}\"")
if(NOT WIN32)
    target_link_libraries(hikari_composition PRIVATE ${CMAKE_DL_LIBS}) # dladdr
endif()
set(HIKARI_DISCORD_CLIENT_ID "1566681222510411967" CACHE STRING "Discord application id for Rich Presence; empty turns it off")
target_sources(hikari_composition PRIVATE discord_ipc.cpp include/hikari/app/discord_ipc.h
    discord_activity.cpp include/hikari/app/discord_activity.h discord_presence.cpp include/hikari/app/discord_presence.h)
target_sources(hikari_composition PRIVATE star_prompt.cpp include/hikari/app/star_prompt.h)
set_source_files_properties(discord_presence.cpp PROPERTIES COMPILE_DEFINITIONS "HIKARI_DISCORD_CLIENT_ID=\"${HIKARI_DISCORD_CLIENT_ID}\"")
target_sources(hikari_composition PRIVATE font_collector_controller.cpp include/hikari/app/font_collector_controller.h)
target_sources(hikari_composition PRIVATE settings_import_store.cpp include/hikari/app/settings_import_store.h
    settings_import_controller.cpp include/hikari/app/settings_import_controller.h)
target_sources(hikari_composition PRIVATE font_catalogs_controller.cpp include/hikari/app/font_catalogs_controller.h)
target_sources(hikari_composition PRIVATE single_instance.cpp include/hikari/app/single_instance.h
    forwarded_launches.cpp include/hikari/app/forwarded_launches.h)
target_sources(hikari_composition PRIVATE matroska_controller.cpp include/hikari/app/matroska_controller.h)
target_sources(hikari_composition PRIVATE application_video_timing.cpp application_timing_helpers.cpp)
target_sources(hikari_composition PRIVATE application_tracking.cpp application_motion.cpp application_layers.cpp application_tag_removal.cpp application_interpolate.cpp)
target_sources(hikari_composition PRIVATE application_translation.cpp)
target_sources(hikari_composition PRIVATE localisation.cpp include/hikari/app/localisation.h application_language.cpp)
target_sources(hikari_composition PRIVATE application_grammar.cpp application_presence.cpp)
target_sources(hikari_composition PRIVATE application_audio.cpp)
target_sources(hikari_composition PRIVATE application_directshow.cpp)
if(WIN32)
    target_link_libraries(hikari_composition PUBLIC hikari_directshow)
    set_property(TARGET hikari_composition APPEND PROPERTY HIKARI_ALLOWED_LINKS hikari_directshow)
endif()
# HikariSub legacy's shortcut, App Paths key and file associations name HikariSub.exe and its
# icon resource ids, so neither may change.
if(WIN32)
    set(HIKARI_RC_VERSION "${PROJECT_VERSION}")
    if(HIKARI_VERSION_SUFFIX)
        string(APPEND HIKARI_RC_VERSION "-${HIKARI_VERSION_SUFFIX}")
    endif()
    set(HIKARI_SPLASH_RC "")
    set(id 201)
    foreach(theme dark light)
        string(TOUPPER "${theme}" upper)
        target_compile_definitions(hikarisub PRIVATE HIKARI_SPLASH_${upper}_FIRST=${id})
        foreach(scale 100 150 200 300)
            set(art "${CMAKE_CURRENT_SOURCE_DIR}/windows/splash/splash-${theme}-${scale}.png")
            if(EXISTS "${art}")
                string(APPEND HIKARI_SPLASH_RC "${id} RCDATA \"${art}\"\n")
            endif()
            math(EXPR id "${id} + 1")
        endforeach()
    endforeach()
    if(IS_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}/windows/splash")
        set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS windows/splash)
    endif()
    configure_file(windows/hikarisub.rc.in "${CMAKE_CURRENT_BINARY_DIR}/hikarisub.rc" @ONLY)
    target_sources(hikarisub PRIVATE "${CMAKE_CURRENT_BINARY_DIR}/hikarisub.rc")
    set_target_properties(hikarisub PROPERTIES OUTPUT_NAME HikariSub WIN32_EXECUTABLE TRUE)
    include("${PROJECT_SOURCE_DIR}/cmake/HikariPackageWindows.cmake")
endif()
