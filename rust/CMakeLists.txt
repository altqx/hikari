hikari_rust_toolchain(HIKARI_RUST_CHANNEL)
set(Rust_TOOLCHAIN "${HIKARI_RUST_CHANNEL}" CACHE STRING "The rustup toolchain rust-toolchain.toml pins" FORCE)
foreach(submodule IN ITEMS corrosion cxx-qt-cmake)
    if(NOT EXISTS "${PROJECT_SOURCE_DIR}/Thirdparty/${submodule}/CMakeLists.txt")
        message(FATAL_ERROR "Rust: the ${submodule} submodule is missing; run `git submodule update --init` in "
            "${PROJECT_SOURCE_DIR}")
    endif()
endforeach()
include(FetchContent)
FetchContent_Declare(Corrosion SOURCE_DIR "${PROJECT_SOURCE_DIR}/Thirdparty/corrosion" OVERRIDE_FIND_PACKAGE)
FetchContent_Declare(CxxQt SOURCE_DIR "${PROJECT_SOURCE_DIR}/Thirdparty/cxx-qt-cmake")
FetchContent_MakeAvailable(Corrosion CxxQt)
hikari_fetch_crates("${Rust_CARGO_CACHED}" "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml")

set(HIKARI_FFMS2_BRIDGE OFF)
set(app_features "")
if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
    set(HIKARI_FFMS2_BRIDGE ON)
    set(app_features FEATURES ffms2-bridge)
endif()
set(HIKARI_FFMS2_BRIDGE ${HIKARI_FFMS2_BRIDGE} PARENT_SCOPE)
corrosion_import_crate(MANIFEST_PATH "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml" CRATES hikari-app-rs FROZEN ${app_features})
if(HIKARI_FFMS2_BRIDGE)
    add_library(hikari_media_c STATIC bridges/ffms2/media_c.c)
    target_include_directories(hikari_media_c PUBLIC "${CMAKE_CURRENT_SOURCE_DIR}/bridges/ffms2")
    target_link_libraries(hikari_media_c PRIVATE Hikari::media_deps)
    set_target_properties(hikari_media_c PROPERTIES C_STANDARD 11 C_STANDARD_REQUIRED ON)
endif()
set(HIKARI_RUST_INCLUDE_DIR "${CMAKE_CURRENT_BINARY_DIR}/include")
file(MAKE_DIRECTORY "${HIKARI_RUST_INCLUDE_DIR}")
set(rust_build_environment "HIKARI_RUST_INCLUDE_DIR=${HIKARI_RUST_INCLUDE_DIR}")
if(HIKARI_DEBUG_SYMBOLS)
    list(APPEND rust_build_environment "CARGO_PROFILE_RELEASE_DEBUG=full" "CARGO_PROFILE_RELEASE_STRIP=none")
endif()
corrosion_set_env_vars(hikari_app_rs ${rust_build_environment})
if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
    # Weak definitions in static archives (compiler_builtins' libm functions, C++23 std::string members) beat libm.so and libstdc++.so unless they come first.
    target_link_options(hikari_app_rs INTERFACE "LINKER:--push-state,--no-as-needed,-lm,-lstdc++,--pop-state")
endif()

add_library(hikari_rust_headers INTERFACE)
target_include_directories(hikari_rust_headers INTERFACE "${HIKARI_RUST_INCLUDE_DIR}"
    "${CMAKE_CURRENT_SOURCE_DIR}/bridges/foundation/include"
    "${CMAKE_CURRENT_SOURCE_DIR}/bridges/document/include")
add_dependencies(hikari_rust_headers cargo-build_hikari_app_rs)

if(NOT BUILD_TESTING)
    return()
endif()

corrosion_import_crate(MANIFEST_PATH "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml" CRATES hikari-perf FROZEN)

set(TEST_ONLY_QML_STATICLIB hikari_qt_qualification)
cxx_qt_import_crate(MANIFEST_PATH "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml" CRATES ${TEST_ONLY_QML_STATICLIB} FROZEN
    QMAKE "$<TARGET_FILE:Qt6::qmake>" QT_MODULES Qt6::Core Qt6::Gui Qt6::Qml Qt6::Quick)
cxx_qt_import_qml_module(hikari_qt_qualification_qml URI Hikari.QtQualification
    SOURCE_CRATE ${TEST_ONLY_QML_STATICLIB})

function(hikari_link_closure target out)
    set(seen "")
    set(queue "${target}")
    while(queue)
        list(POP_FRONT queue current)
        if(current IN_LIST seen OR NOT TARGET "${current}")
            continue()
        endif()
        list(APPEND seen "${current}")
        foreach(property LINK_LIBRARIES INTERFACE_LINK_LIBRARIES)
            get_target_property(items "${current}" ${property})
            if(items)
                string(REGEX MATCHALL "[A-Za-z0-9_.+:-]+" names "${items}")
                list(APPEND queue ${names})
            endif()
        endforeach()
    endwhile()
    set(${out} "${seen}" PARENT_SCOPE)
endfunction()

function(hikari_list_rust_binaries test_only output)
    set(rows "")
    set(directories "${PROJECT_SOURCE_DIR}")
    while(directories)
        list(POP_FRONT directories directory)
        get_directory_property(subdirectories DIRECTORY "${directory}" SUBDIRECTORIES)
        list(APPEND directories ${subdirectories})
        get_directory_property(targets DIRECTORY "${directory}" BUILDSYSTEM_TARGETS)
        foreach(target IN LISTS targets)
            get_target_property(type ${target} TYPE)
            if(NOT type MATCHES "^(EXECUTABLE|SHARED_LIBRARY|MODULE_LIBRARY)$")
                continue()
            endif()
            hikari_link_closure(${target} links)
            set(links_app 0)
            set(links_test_only 0)
            if(hikari_app_rs IN_LIST links)
                set(links_app 1)
            endif()
            if(test_only IN_LIST links)
                set(links_test_only 1)
            endif()
            if(links_app OR links_test_only)
                cmake_path(RELATIVE_PATH directory BASE_DIRECTORY "${PROJECT_SOURCE_DIR}" OUTPUT_VARIABLE relative)
                list(APPEND rows "${target}|${relative}|${links_app}|${links_test_only}")
            endif()
        endforeach()
    endwhile()
    list(JOIN rows "\n" text)
    file(WRITE "${output}" "${text}\n")
endfunction()
set(rust_binaries "${CMAKE_CURRENT_BINARY_DIR}/rust-binaries.txt")
cmake_language(EVAL CODE "cmake_language(DEFER DIRECTORY [[${PROJECT_SOURCE_DIR}]]
    CALL hikari_list_rust_binaries [[${TEST_ONLY_QML_STATICLIB}]] [[${rust_binaries}]])")

set(HIKARI_RUST_TOOL_DOWNLOADS "${CMAKE_BINARY_DIR}/rust-tool-downloads" CACHE PATH
    "Folder the pinned cargo-nextest and cargo-deny are fetched into (seed it to configure offline)")
hikari_fetch_rust_tools("${HIKARI_RUST_TOOL_DOWNLOADS}")

get_filename_component(toolchain_bin "${Rust_CARGO_CACHED}" DIRECTORY)
set(cargo_environment
    "PATH=path_list_prepend:${toolchain_bin}"
    "CARGO=set:${Rust_CARGO_CACHED}"
    "RUSTC=set:${Rust_COMPILER_CACHED}"
    "RUSTUP_TOOLCHAIN=set:${HIKARI_RUST_CHANNEL}"
    "CARGO_TARGET_DIR=set:${CMAKE_CURRENT_BINARY_DIR}/test-target"
    "CC=set:${CMAKE_C_COMPILER}"
    "CXX=set:${CMAKE_CXX_COMPILER}"
    "QMAKE=set:$<TARGET_FILE:Qt6::qmake>")
set(workspace "${CMAKE_CURRENT_SOURCE_DIR}")
set_property(GLOBAL PROPERTY HIKARI_CARGO_TEST_ENVIRONMENT "${cargo_environment}")
set_property(GLOBAL PROPERTY HIKARI_CARGO_NEXTEST "${HIKARI_CARGO_NEXTEST}")

add_test(NAME rust.nextest
    COMMAND "${HIKARI_CARGO_NEXTEST}" nextest run --workspace --exclude hikari-ffms2-bridge --locked --offline --no-fail-fast
    WORKING_DIRECTORY "${workspace}")
add_test(NAME rust.clippy
    COMMAND "${Rust_CARGO_CACHED}" clippy --workspace --all-targets --locked --offline -- -D warnings
    WORKING_DIRECTORY "${workspace}")
add_test(NAME rust.fmt
    COMMAND "${Rust_CARGO_CACHED}" fmt --all --check
    WORKING_DIRECTORY "${workspace}")
add_test(NAME rust.deny
    COMMAND "${HIKARI_CARGO_DENY}" --manifest-path "${workspace}/Cargo.toml" --frozen check licenses bans sources
    WORKING_DIRECTORY "${workspace}")
add_test(NAME rust.deny-dev-violation-rejected
    COMMAND "${HIKARI_CARGO_DENY}" --color never --config "${workspace}/deny.toml"
        --manifest-path "${PROJECT_SOURCE_DIR}/tests/rust/fixtures/dev-dep-violation/workspace/Cargo.toml"
        --frozen check licenses bans sources
    WORKING_DIRECTORY "${workspace}")
add_test(NAME rust.bench-deny
    COMMAND "${HIKARI_CARGO_DENY}" --manifest-path "${workspace}/bench/Cargo.toml" --locked check licenses bans sources
    WORKING_DIRECTORY "${workspace}/bench")
add_test(NAME rust.bench-deny-dev-violation-rejected
    COMMAND "${HIKARI_CARGO_DENY}" --color never --config "${workspace}/bench/deny.toml"
        --manifest-path "${PROJECT_SOURCE_DIR}/tests/rust/fixtures/dev-dep-violation/workspace/Cargo.toml"
        --frozen check licenses bans sources
    WORKING_DIRECTORY "${workspace}/bench")
add_test(NAME rust.unsafe-only-in-bridges
    COMMAND "${CMAKE_COMMAND}" "-DWORKSPACE=${workspace}" -P "${CMAKE_CURRENT_SOURCE_DIR}/check_unsafe.cmake")
add_test(NAME rust.qml-cache-reads-current-types
    COMMAND "${CMAKE_COMMAND}" "-DWORKSPACE=${workspace}" "-DCARGO=${Rust_CARGO_CACHED}"
        "-DSCRATCH=${CMAKE_CURRENT_BINARY_DIR}/qml-cache-check" -P "${CMAKE_CURRENT_SOURCE_DIR}/check_qml_cache.cmake")
add_test(NAME rust.one-staticlib
    COMMAND "${CMAKE_COMMAND}" "-DWORKSPACE=${workspace}" "-DTEST_ONLY_QML_STATICLIB=${TEST_ONLY_QML_STATICLIB}"
        -P "${CMAKE_CURRENT_SOURCE_DIR}/check_one_staticlib.cmake")
add_test(NAME rust.test-only-staticlib-stays-in-tests
    COMMAND "${CMAKE_COMMAND}" "-DBINARIES=${rust_binaries}" "-DTEST_ONLY_QML_STATICLIB=${TEST_ONLY_QML_STATICLIB}"
        -P "${CMAKE_CURRENT_SOURCE_DIR}/check_test_only_staticlib.cmake")
add_test(NAME rust.test-only-staticlib-violation-rejected
    COMMAND "${CMAKE_COMMAND}" "-DBINARIES=${PROJECT_SOURCE_DIR}/tests/rust/fixtures/test-only-staticlib-shipped.txt"
        "-DTEST_ONLY_QML_STATICLIB=${TEST_ONLY_QML_STATICLIB}" -P "${CMAKE_CURRENT_SOURCE_DIR}/check_test_only_staticlib.cmake")
set_tests_properties(rust.test-only-staticlib-violation-rejected PROPERTIES PASS_REGULAR_EXPRESSION
    "hikarisub links hikari_qt_qualification and hikari_app_rs\n.*hikari_plugin_helper links hikari_qt_qualification from src/helpers/plugin, outside tests/")
add_test(NAME rust.one-staticlib-violation-rejected
    COMMAND "${CMAKE_COMMAND}" "-DWORKSPACE=${PROJECT_SOURCE_DIR}/tests/rust/fixtures/two-staticlibs"
        -P "${CMAKE_CURRENT_SOURCE_DIR}/check_one_staticlib.cmake")
set_tests_properties(rust.deny-dev-violation-rejected rust.bench-deny-dev-violation-rejected PROPERTIES
    PASS_REGULAR_EXPRESSION "bans FAILED, licenses FAILED")
set_tests_properties(rust.one-staticlib-violation-rejected PROPERTIES
    PASS_REGULAR_EXPRESSION "Rust static libraries: staticlibs/app, staticlibs/helpers\\.")
set_tests_properties(rust.nextest rust.clippy rust.fmt rust.deny rust.deny-dev-violation-rejected
    rust.bench-deny rust.bench-deny-dev-violation-rejected rust.qml-cache-reads-current-types PROPERTIES
    ENVIRONMENT_MODIFICATION "${cargo_environment}")
set_tests_properties(rust.nextest rust.clippy rust.qml-cache-reads-current-types PROPERTIES
    RESOURCE_LOCK rust-test-target TIMEOUT 600)
set_tests_properties(rust.nextest rust.clippy rust.fmt rust.deny rust.deny-dev-violation-rejected
    rust.bench-deny rust.bench-deny-dev-violation-rejected rust.unsafe-only-in-bridges
    rust.qml-cache-reads-current-types rust.one-staticlib rust.one-staticlib-violation-rejected
    rust.test-only-staticlib-stays-in-tests rust.test-only-staticlib-violation-rejected PROPERTIES LABELS rust)
# MUST KILL: rust.bench-deny may fetch crates (--locked, not --frozen); the full build never fetches rust/bench's.
set_tests_properties(rust.bench-deny PROPERTIES TIMEOUT 300)
set_tests_properties(rust.fmt rust.deny rust.deny-dev-violation-rejected rust.bench-deny-dev-violation-rejected
    rust.unsafe-only-in-bridges rust.one-staticlib rust.one-staticlib-violation-rejected
    rust.test-only-staticlib-stays-in-tests rust.test-only-staticlib-violation-rejected PROPERTIES TIMEOUT 60)

set(HIKARI_FUZZ_SECONDS 30 CACHE STRING "Seconds each cargo-fuzz target runs under ctest -L fuzz")
file(GLOB fuzz_sources CONFIGURE_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/fuzz/fuzz_targets/*.rs")
foreach(source IN LISTS fuzz_sources)
    cmake_path(GET source STEM fuzz_target)
    add_test(NAME rust.fuzz.${fuzz_target}
        COMMAND "${CMAKE_COMMAND}" "-DFUZZ_DIR=${CMAKE_CURRENT_SOURCE_DIR}/fuzz" "-DTARGET=${fuzz_target}"
            "-DSECONDS=${HIKARI_FUZZ_SECONDS}" "-DSCRATCH=${CMAKE_CURRENT_BINARY_DIR}/fuzz" "-DRUSTUP=${HIKARI_RUSTUP}"
            -P "${CMAKE_CURRENT_SOURCE_DIR}/run_fuzz.cmake")
    math(EXPR fuzz_timeout "${HIKARI_FUZZ_SECONDS} + 900")
    set_tests_properties(rust.fuzz.${fuzz_target} PROPERTIES LABELS fuzz SKIP_REGULAR_EXPRESSION "fuzz skipped:"
        RESOURCE_LOCK rust-fuzz TIMEOUT ${fuzz_timeout}
        ENVIRONMENT_MODIFICATION "CC=set:${CMAKE_C_COMPILER};CXX=set:${CMAKE_CXX_COMPILER}")
endforeach()
