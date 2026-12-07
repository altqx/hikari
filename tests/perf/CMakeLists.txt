add_executable(hikari_core_perf core_perf.cpp)
target_link_libraries(hikari_core_perf PRIVATE hikari_perf_harness hikari_backends hikari_application hikari_core)
add_test(NAME perf.core
    COMMAND hikari_core_perf "${CMAKE_BINARY_DIR}/perf-report-core.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json")
set_tests_properties(perf.core PROPERTIES LABELS perf TIMEOUT 600 RUN_SERIAL TRUE)

add_executable(hikari_ui_perf ui_perf.cpp)
target_link_libraries(hikari_ui_perf PRIVATE hikari_perf_harness hikari_ui hikari_core Qt6::Gui)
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

add_executable(hikari_perf_shell shell_perf.cpp)
target_link_libraries(hikari_perf_shell PRIVATE hikari_perf_harness hikari_composition
    hikari_test_url_recorder hikari_test_desktop_routes Qt6::Test)
add_dependencies(hikari_perf_shell hikari_media_helper hikari_media_fixtures)
add_test(NAME perf.shell
    COMMAND hikari_perf_shell "${CMAKE_BINARY_DIR}/perf-report-shell.json"
            "${CMAKE_CURRENT_SOURCE_DIR}/reference-hosts.json" --work "${CMAKE_CURRENT_BINARY_DIR}/perf-shell"
            --video "${CMAKE_BINARY_DIR}/tests/backends/media-fixtures/cfr.mkv")
set_tests_properties(perf.shell PROPERTIES LABELS perf TIMEOUT 3600 RUN_SERIAL TRUE ENVIRONMENT "QT_QPA_PLATFORM=offscreen")
