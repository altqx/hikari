if(UNIX)
    add_test(NAME tools.winix-hotplug-script
        COMMAND bash "${CMAKE_CURRENT_SOURCE_DIR}/hotplug_script_test.sh"
            "${HikariSub_SOURCE_DIR}" "${CMAKE_CURRENT_BINARY_DIR}/winix-hotplug")
    set_tests_properties(tools.winix-hotplug-script PROPERTIES LABELS "tools" TIMEOUT 60)
endif()

find_package(Python3 COMPONENTS Interpreter REQUIRED)
add_test(NAME tools.desktop-dependencies
    COMMAND "${Python3_EXECUTABLE}" -B "${CMAKE_CURRENT_SOURCE_DIR}/desktop_dependencies_tests.py")
set_tests_properties(tools.desktop-dependencies PROPERTIES LABELS "tools;packaging" TIMEOUT 60)
add_test(NAME tools.make-update-manifest
    COMMAND "${Python3_EXECUTABLE}" -B "${CMAKE_CURRENT_SOURCE_DIR}/make_update_manifest_tests.py")
set_tests_properties(tools.make-update-manifest PROPERTIES LABELS "tools" TIMEOUT 60)
add_test(NAME tools.make-ai-manifest
    COMMAND "${Python3_EXECUTABLE}" -B "${CMAKE_CURRENT_SOURCE_DIR}/make_ai_manifest_tests.py")
set_tests_properties(tools.make-ai-manifest PROPERTIES LABELS "tools" TIMEOUT 60)
add_test(NAME tools.draw-icons
    COMMAND "${Python3_EXECUTABLE}" -B "${CMAKE_CURRENT_SOURCE_DIR}/draw_icons_tests.py")
set_tests_properties(tools.draw-icons PROPERTIES LABELS "tools" TIMEOUT 60)
add_test(NAME tools.app-icons
    COMMAND "${Python3_EXECUTABLE}" -B "${CMAKE_CURRENT_SOURCE_DIR}/app_icons_tests.py")
set_tests_properties(tools.app-icons PROPERTIES LABELS "tools;packaging" TIMEOUT 60)
add_test(NAME tools.plugin-guide
    COMMAND "${Python3_EXECUTABLE}" -B "${CMAKE_CURRENT_SOURCE_DIR}/plugin_guide_tests.py")
set_tests_properties(tools.plugin-guide PROPERTIES LABELS "tools" TIMEOUT 60)
add_test(NAME tools.perf-nightly
    COMMAND "${Python3_EXECUTABLE}" -B "${CMAKE_CURRENT_SOURCE_DIR}/perf_nightly_tests.py")
set_tests_properties(tools.perf-nightly PROPERTIES LABELS "tools" TIMEOUT 60)
add_test(NAME tools.heap-compare
    COMMAND "${Python3_EXECUTABLE}" -B "${CMAKE_CURRENT_SOURCE_DIR}/heap_compare_tests.py")
set_tests_properties(tools.heap-compare PROPERTIES LABELS "tools" TIMEOUT 60)
add_test(NAME tools.perf-sampler
    COMMAND "${Python3_EXECUTABLE}" -B "${CMAKE_CURRENT_SOURCE_DIR}/perf_sampler_tests.py")
set_tests_properties(tools.perf-sampler PROPERTIES LABELS "tools" TIMEOUT 60)
add_test(NAME tools.callgrind-summary
    COMMAND "${Python3_EXECUTABLE}" -B "${CMAKE_CURRENT_SOURCE_DIR}/callgrind_summary_tests.py")
set_tests_properties(tools.callgrind-summary PROPERTIES LABELS "tools" TIMEOUT 60)
add_test(NAME tools.vcpkg-tool-download
    COMMAND "${CMAKE_COMMAND}" "-DWORK=${CMAKE_CURRENT_BINARY_DIR}/vcpkg-tool-download"
        -P "${CMAKE_CURRENT_SOURCE_DIR}/vcpkg_tool_download_tests.cmake")
set_tests_properties(tools.vcpkg-tool-download PROPERTIES LABELS "tools" TIMEOUT 60)
