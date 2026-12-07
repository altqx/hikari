hikari_rust_toolchain(HIKARI_RUST_CHANNEL)
set(Rust_TOOLCHAIN "${HIKARI_RUST_CHANNEL}" CACHE STRING "The rustup toolchain rust-toolchain.toml pins" FORCE)
if(NOT EXISTS "${PROJECT_SOURCE_DIR}/Thirdparty/corrosion/cmake/Corrosion.cmake")
    message(FATAL_ERROR "Rust: the Corrosion submodule is missing; run `git submodule update --init` in "
        "${PROJECT_SOURCE_DIR}")
endif()
list(APPEND CMAKE_MODULE_PATH "${PROJECT_SOURCE_DIR}/Thirdparty/corrosion/cmake")
include(Corrosion)
hikari_fetch_crates("${Rust_CARGO_CACHED}" "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml")

corrosion_import_crate(MANIFEST_PATH "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml" CRATES hikari-app-rs hikari-helpers-rs FROZEN)
set(HIKARI_RUST_INCLUDE_DIR "${CMAKE_CURRENT_BINARY_DIR}/include")
file(MAKE_DIRECTORY "${HIKARI_RUST_INCLUDE_DIR}")
set(rust_build_environment "HIKARI_RUST_INCLUDE_DIR=${HIKARI_RUST_INCLUDE_DIR}")
if(HIKARI_DEBUG_SYMBOLS)
    list(APPEND rust_build_environment "CARGO_PROFILE_RELEASE_DEBUG=full" "CARGO_PROFILE_RELEASE_STRIP=none")
endif()
corrosion_set_env_vars(hikari_app_rs ${rust_build_environment})
corrosion_set_env_vars(hikari_helpers_rs ${rust_build_environment})

add_library(hikari_rust_headers INTERFACE)
target_include_directories(hikari_rust_headers INTERFACE "${HIKARI_RUST_INCLUDE_DIR}"
    "${CMAKE_CURRENT_SOURCE_DIR}/bridges/foundation/include")
add_dependencies(hikari_rust_headers cargo-build_hikari_app_rs cargo-build_hikari_helpers_rs)

if(NOT BUILD_TESTING)
    return()
endif()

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
    COMMAND "${HIKARI_CARGO_NEXTEST}" nextest run --workspace --locked --offline --no-fail-fast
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
add_test(NAME rust.unsafe-only-in-bridges
    COMMAND "${CMAKE_COMMAND}" "-DWORKSPACE=${workspace}" -P "${CMAKE_CURRENT_SOURCE_DIR}/check_unsafe.cmake")
set_tests_properties(rust.nextest rust.clippy rust.fmt rust.deny PROPERTIES
    ENVIRONMENT_MODIFICATION "${cargo_environment}")
set_tests_properties(rust.nextest rust.clippy PROPERTIES RESOURCE_LOCK rust-test-target TIMEOUT 600)
set_tests_properties(rust.nextest rust.clippy rust.fmt rust.deny rust.unsafe-only-in-bridges PROPERTIES
    LABELS rust)
set_tests_properties(rust.fmt rust.deny rust.unsafe-only-in-bridges PROPERTIES TIMEOUT 60)
