hikari_rust_toolchain(HIKARI_RUST_CHANNEL)
set(Rust_TOOLCHAIN "${HIKARI_RUST_CHANNEL}" CACHE STRING "The rustup toolchain rust-toolchain.toml pins" FORCE)
if(NOT EXISTS "${PROJECT_SOURCE_DIR}/Thirdparty/corrosion/cmake/Corrosion.cmake")
    message(FATAL_ERROR "Rust: the Corrosion submodule is missing; run `git submodule update --init` in "
        "${PROJECT_SOURCE_DIR}")
endif()
list(APPEND CMAKE_MODULE_PATH "${PROJECT_SOURCE_DIR}/Thirdparty/corrosion/cmake")
include(Corrosion)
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
    "CXX=set:${CMAKE_CXX_COMPILER}")
set(workspace "${CMAKE_CURRENT_SOURCE_DIR}")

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
add_test(NAME rust.one-staticlib
    COMMAND "${CMAKE_COMMAND}" "-DWORKSPACE=${workspace}" -P "${CMAKE_CURRENT_SOURCE_DIR}/check_one_staticlib.cmake")
add_test(NAME rust.one-staticlib-violation-rejected
    COMMAND "${CMAKE_COMMAND}" "-DWORKSPACE=${PROJECT_SOURCE_DIR}/tests/rust/fixtures/two-staticlibs"
        -P "${CMAKE_CURRENT_SOURCE_DIR}/check_one_staticlib.cmake")
set_tests_properties(rust.deny-dev-violation-rejected rust.bench-deny-dev-violation-rejected PROPERTIES
    PASS_REGULAR_EXPRESSION "bans FAILED, licenses FAILED")
set_tests_properties(rust.one-staticlib-violation-rejected PROPERTIES
    PASS_REGULAR_EXPRESSION "Rust static libraries: staticlibs/app, staticlibs/helpers\\.")
set_tests_properties(rust.nextest rust.clippy rust.fmt rust.deny rust.deny-dev-violation-rejected
    rust.bench-deny rust.bench-deny-dev-violation-rejected PROPERTIES
    ENVIRONMENT_MODIFICATION "${cargo_environment}")
set_tests_properties(rust.nextest rust.clippy PROPERTIES RESOURCE_LOCK rust-test-target TIMEOUT 600)
set_tests_properties(rust.nextest rust.clippy rust.fmt rust.deny rust.deny-dev-violation-rejected
    rust.bench-deny rust.bench-deny-dev-violation-rejected rust.unsafe-only-in-bridges
    rust.one-staticlib rust.one-staticlib-violation-rejected PROPERTIES LABELS rust)
# MUST KILL: rust.bench-deny may fetch crates (--locked, not --frozen); the full build never fetches rust/bench's.
set_tests_properties(rust.bench-deny PROPERTIES TIMEOUT 300)
set_tests_properties(rust.fmt rust.deny rust.deny-dev-violation-rejected rust.bench-deny-dev-violation-rejected
    rust.unsafe-only-in-bridges rust.one-staticlib rust.one-staticlib-violation-rejected
    PROPERTIES TIMEOUT 60)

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
