add_executable(hikari_core_perf core_perf.cpp)
target_link_libraries(hikari_core_perf PRIVATE hikari_perf_harness hikari_backends hikari_application hikari_core)
add_test(NAME perf.core
    COMMAND hikari_core_perf "${CMAKE_BINARY_DIR}/perf-report-core.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.core PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE)

add_executable(hikari_ui_perf ui_perf.cpp)
target_link_libraries(hikari_ui_perf PRIVATE hikari_perf_harness hikari_ui hikari_core Qt6::Gui)
target_include_directories(hikari_ui_perf PRIVATE ${PROJECT_SOURCE_DIR}/src/core)
add_test(NAME perf.ui
    COMMAND hikari_ui_perf "${CMAKE_BINARY_DIR}/perf-report-ui.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.ui PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE ENVIRONMENT "QT_QPA_PLATFORM=offscreen")

add_library(hikari_perf_heavy_script STATIC heavy_script.cpp)
target_link_libraries(hikari_perf_heavy_script PUBLIC Qt6::Core)
target_compile_features(hikari_perf_heavy_script PUBLIC cxx_std_23)
target_compile_definitions(hikari_perf_heavy_script PRIVATE
    HIKARI_TEST_FONT="${HIKARI_QT_PREFIX}/../../Examples/Qt-${HIKARI_QT_VERSION}/quickcontrols/wearable/WearableStyle/fonts/TitilliumWeb-Regular.ttf")

add_executable(hikari_subtitle_perf subtitle_perf.cpp)
target_link_libraries(hikari_subtitle_perf PRIVATE hikari_perf_harness hikari_perf_heavy_script hikari_backends Qt6::Core)
add_test(NAME perf.subtitles
    COMMAND hikari_subtitle_perf "${CMAKE_BINARY_DIR}/perf-report-subtitles.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.subtitles PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE)

add_executable(hikari_seek_perf seek_perf.cpp)
target_link_libraries(hikari_seek_perf PRIVATE hikari_perf_harness hikari_perf_heavy_script hikari_backends
    hikari_application Qt6::Core)
target_compile_definitions(hikari_seek_perf PRIVATE HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>")
add_dependencies(hikari_seek_perf hikari_media_helper hikari_media_fixtures)
add_test(NAME perf.seek
    COMMAND hikari_seek_perf "${CMAKE_BINARY_DIR}/perf-report-seek.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json"
            "${CMAKE_BINARY_DIR}/tests/backends/media-fixtures/slowseek.mkv")
set_tests_properties(perf.seek PROPERTIES LABELS perf TIMEOUT 3600 RUN_SERIAL TRUE)

add_executable(hikari_overlay_zoom_perf overlay_zoom_perf.cpp)
target_link_libraries(hikari_overlay_zoom_perf PRIVATE hikari_perf_harness hikari_perf_heavy_script hikari_backends
    hikari_application Qt6::Core)
target_compile_definitions(hikari_overlay_zoom_perf PRIVATE HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>")
add_dependencies(hikari_overlay_zoom_perf hikari_media_helper hikari_media_fixtures)
add_test(NAME perf.overlay_zoom
    COMMAND hikari_overlay_zoom_perf "${CMAKE_BINARY_DIR}/perf-report-overlay-zoom.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json"
            "${CMAKE_BINARY_DIR}/tests/backends/media-fixtures/slowseek.mkv")
set_tests_properties(perf.overlay_zoom PROPERTIES LABELS perf TIMEOUT 3600 RUN_SERIAL TRUE)

add_executable(hikari_video_perf video_perf.cpp)
target_link_libraries(hikari_video_perf PRIVATE hikari_perf_harness hikari_backends Qt6::Core)
target_compile_definitions(hikari_video_perf PRIVATE HIKARI_MEDIA_HELPER="$<TARGET_FILE:hikari_media_helper>")
add_dependencies(hikari_video_perf hikari_media_helper hikari_media_fixtures)
add_test(NAME perf.video
    COMMAND hikari_video_perf "${CMAKE_BINARY_DIR}/perf-report-video.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json"
            "${CMAKE_BINARY_DIR}/tests/backends/media-fixtures/slowseek.mkv")
set_tests_properties(perf.video PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE)

add_executable(hikari_keyframes_perf keyframes_perf.cpp ../application/legacy_keyframe_files.cpp)
target_link_libraries(hikari_keyframes_perf PRIVATE hikari_perf_harness hikari_backends Qt6::Core)
add_test(NAME perf.keyframes
    COMMAND hikari_keyframes_perf "${CMAKE_BINARY_DIR}/perf-report-keyframes.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.keyframes PROPERTIES LABELS perf TIMEOUT 900 RUN_SERIAL TRUE)

add_executable(hikari_scrub_perf scrub_perf.cpp)
target_link_libraries(hikari_scrub_perf PRIVATE hikari_perf_harness hikari_composition)
foreach(mode keyed unkeyed)
    add_test(NAME perf.scrub.${mode}
        COMMAND hikari_scrub_perf "${CMAKE_BINARY_DIR}/perf-report-scrub-${mode}.json"
                "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json" ${mode})
    set_tests_properties(perf.scrub.${mode} PROPERTIES LABELS perf TIMEOUT 1800 RUN_SERIAL TRUE
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen")
endforeach()

hikari_add_gtest(hikari_perf_harness_tests SOURCES harness_tests.cpp
    LIBRARIES hikari_perf_fresh LABELS control)

add_executable(hikari_spelling_perf spelling_perf.cpp)
target_link_libraries(hikari_spelling_perf PRIVATE hikari_perf_harness hikari_backends)
target_compile_definitions(hikari_spelling_perf PRIVATE
    HIKARI_SPELLING_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/spelling")
add_test(NAME perf.spelling
    COMMAND hikari_spelling_perf "${CMAKE_BINARY_DIR}/perf-report-spelling.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.spelling PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE)

add_executable(hikari_perf_app app_perf.cpp)
target_link_libraries(hikari_perf_app PRIVATE hikari_perf_fresh Qt6::Core)
add_dependencies(hikari_perf_app hikarisub)
add_test(NAME perf.app
    COMMAND hikari_perf_app "${CMAKE_BINARY_DIR}/perf-report-app.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json" --app $<TARGET_FILE:hikarisub>
            --work "${CMAKE_CURRENT_BINARY_DIR}/perf-app")
set_tests_properties(perf.app PROPERTIES LABELS perf TIMEOUT 1800 RUN_SERIAL TRUE ENVIRONMENT "QT_QPA_PLATFORM=offscreen")

add_test(NAME perf.app.rs
    COMMAND hikari-perf-app "${CMAKE_BINARY_DIR}/perf-report-app-rs.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json" --app $<TARGET_FILE:hikarisub>
            --work "${CMAKE_CURRENT_BINARY_DIR}/perf-app-rs")
set_tests_properties(perf.app.rs PROPERTIES LABELS perf TIMEOUT 1800 RUN_SERIAL TRUE
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen")

add_executable(hikari_perf_shell shell_perf.cpp)
target_link_libraries(hikari_perf_shell PRIVATE hikari_perf_harness hikari_composition
    hikari_test_url_recorder hikari_test_desktop_routes Qt6::Test Qt6::GuiPrivate)
add_dependencies(hikari_perf_shell hikari_media_helper hikari_media_fixtures)
add_test(NAME perf.shell
    COMMAND hikari_perf_shell "${CMAKE_BINARY_DIR}/perf-report-shell.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json" --work "${CMAKE_CURRENT_BINARY_DIR}/perf-shell"
            --video "${CMAKE_BINARY_DIR}/tests/backends/media-fixtures/cfr.mkv"
            --video-1080p "${CMAKE_BINARY_DIR}/tests/backends/media-fixtures/slowseek.mkv")
set_tests_properties(perf.shell PROPERTIES LABELS perf TIMEOUT 3600 RUN_SERIAL TRUE ENVIRONMENT "QT_QPA_PLATFORM=offscreen")

add_executable(hikari_video_kernels_perf video_kernels_perf.cpp)
target_link_libraries(hikari_video_kernels_perf PRIVATE hikari_perf_harness hikari_backends hikari_application
    Qt6::Multimedia)
add_test(NAME perf.video_kernels
    COMMAND hikari_video_kernels_perf "${CMAKE_BINARY_DIR}/perf-report-video-kernels.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.video_kernels PROPERTIES LABELS perf TIMEOUT 1200 RUN_SERIAL TRUE)

add_executable(hikari_lualib_perf lualib_perf.cpp)
target_link_libraries(hikari_lualib_perf PRIVATE hikari_perf_harness hikari_backends Qt6::Core)
target_compile_definitions(hikari_lualib_perf PRIVATE
    HIKARI_LUA_HELPER="$<TARGET_FILE:hikari_lua_helper>"
    HIKARI_LUA_INCLUDE="${HIKARI_AUTOMATION_STAGE}/Include"
    HIKARI_AUTOLOAD_DIR="${HIKARI_AUTOMATION_STAGE}/Autoload")
add_dependencies(hikari_lualib_perf hikari_lua_helper hikari_automation_stage)
add_test(NAME perf.lualib
    COMMAND hikari_lualib_perf "${CMAKE_BINARY_DIR}/perf-report-lualib.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.lualib PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE)

add_executable(hikari_tools_perf tools_perf.cpp)
target_link_libraries(hikari_tools_perf PRIVATE hikari_perf_harness hikari_backends hikari_application hikari_core)
add_test(NAME perf.tools
    COMMAND hikari_tools_perf "${CMAKE_BINARY_DIR}/perf-report-tools.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.tools PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE)

add_executable(hikari_api_perf api_perf.cpp)
target_link_libraries(hikari_api_perf PRIVATE hikari_perf_harness hikari_api hikari_plugins hikari_application hikari_core)
add_test(NAME perf.api
    COMMAND hikari_api_perf "${CMAKE_BINARY_DIR}/perf-report-api.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.api PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE)

add_executable(hikari_ai_perf ai_perf.cpp)
target_link_libraries(hikari_ai_perf PRIVATE hikari_perf_harness hikari_composition
    hikari_test_url_recorder hikari_test_desktop_routes Qt6::Core Qt6::Gui)
target_compile_definitions(hikari_ai_perf PRIVATE HIKARI_FAKE_AI_SIDECAR="$<TARGET_FILE:hikari_fake_ai_sidecar>")
add_dependencies(hikari_ai_perf hikari_fake_ai_sidecar)
add_test(NAME perf.ai
    COMMAND hikari_ai_perf "${CMAKE_BINARY_DIR}/perf-report-ai.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.ai PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE ENVIRONMENT "QT_QPA_PLATFORM=offscreen")

add_executable(hikari_base64_perf base64_perf.cpp ../api/legacy_base64.cpp)
target_link_libraries(hikari_base64_perf PRIVATE hikari_perf_harness hikari_api hikari_backends hikari_application hikari_core)
add_test(NAME perf.base64
    COMMAND hikari_base64_perf "${CMAKE_BINARY_DIR}/perf-report-base64.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.base64 PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE)

add_executable(hikari_fx_perf fx_perf.cpp)
target_link_libraries(hikari_fx_perf PRIVATE hikari_perf_harness hikari_ui hikari_application hikari_core Qt6::Gui)
add_test(NAME perf.fx
    COMMAND hikari_fx_perf "${CMAKE_BINARY_DIR}/perf-report-fx.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.fx PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE ENVIRONMENT "QT_QPA_PLATFORM=offscreen")

add_executable(hikari_events_problems_perf events_problems_perf.cpp)
target_link_libraries(hikari_events_problems_perf PRIVATE hikari_perf_harness hikari_api hikari_application hikari_core)
add_test(NAME perf.events_problems
    COMMAND hikari_events_problems_perf "${CMAKE_BINARY_DIR}/perf-report-events-problems.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.events_problems PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE)

add_executable(hikari_problems_grants_perf problems_grants_perf.cpp)
target_link_libraries(hikari_problems_grants_perf PRIVATE hikari_perf_harness hikari_api hikari_application hikari_core)
add_test(NAME perf.problems_grants
    COMMAND hikari_problems_grants_perf "${CMAKE_BINARY_DIR}/perf-report-problems-grants.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.problems_grants PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE)

add_executable(hikari_overlay_perf overlay_perf.cpp)
target_link_libraries(hikari_overlay_perf PRIVATE hikari_perf_harness hikari_application hikari_core)
add_test(NAME perf.overlay
    COMMAND hikari_overlay_perf "${CMAKE_BINARY_DIR}/perf-report-overlay.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.overlay PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE)
