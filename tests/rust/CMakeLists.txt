hikari_add_gtest(hikari_rust_bridge_tests SOURCES rust_bridge_tests.cpp LIBRARIES hikari_app_rs hikari_rust_headers
    LABELS rust)

hikari_add_quicktest(hikari_rust_qt_qualification_tests QML_DIR "${CMAKE_CURRENT_SOURCE_DIR}/qt-qualification")
target_link_libraries(hikari_rust_qt_qualification_tests PRIVATE hikari_qt_qualification_qml)

if(UNIX AND NOT APPLE AND CMAKE_NM AND CMAKE_READELF)
    add_executable(hikari_rust_libm_probe libm_probe.cpp)
    target_link_libraries(hikari_rust_libm_probe PRIVATE hikari_app_rs)
    add_executable(hikari_rust_libm_probe_unordered libm_probe.cpp)
    target_link_libraries(hikari_rust_libm_probe_unordered PRIVATE hikari_app_rs-static)
    foreach(probe hikari_rust_libm_probe hikari_rust_libm_probe_unordered)
        target_compile_options(${probe} PRIVATE -fno-builtin)
    endforeach()
    set(check_binary_math "${PROJECT_SOURCE_DIR}/tests/modules/check_binary_math.cmake")
    add_test(NAME rust.libm-from-glibc
        COMMAND "${CMAKE_COMMAND}" -DNM=${CMAKE_NM} -DREADELF=${CMAKE_READELF}
            "-DBINARIES=$<TARGET_FILE:hikari_rust_libm_probe>" -P "${check_binary_math}")
    set_tests_properties(rust.libm-from-glibc PROPERTIES LABELS rust)
    add_test(NAME rust.libm-from-glibc-violation-rejected
        COMMAND "${CMAKE_COMMAND}" -DNM=${CMAKE_NM} -DREADELF=${CMAKE_READELF}
            "-DBINARIES=$<TARGET_FILE:hikari_rust_libm_probe_unordered>" -P "${check_binary_math}")
    set_tests_properties(rust.libm-from-glibc-violation-rejected PROPERTIES LABELS "rust;control"
        PASS_REGULAR_EXPRESSION "hikari_rust_libm_probe_unordered defines fmod itself")
endif()
