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

corrosion_import_crate(MANIFEST_PATH "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml" CRATES hikari-app-rs FROZEN)
set(HIKARI_RUST_INCLUDE_DIR "${CMAKE_CURRENT_BINARY_DIR}/include")
file(MAKE_DIRECTORY "${HIKARI_RUST_INCLUDE_DIR}")
set(rust_build_environment "HIKARI_RUST_INCLUDE_DIR=${HIKARI_RUST_INCLUDE_DIR}")
if(HIKARI_DEBUG_SYMBOLS)
    list(APPEND rust_build_environment "CARGO_PROFILE_RELEASE_DEBUG=full" "CARGO_PROFILE_RELEASE_STRIP=none")
endif()
corrosion_set_env_vars(hikari_app_rs ${rust_build_environment})

add_library(hikari_rust_headers INTERFACE)
target_include_directories(hikari_rust_headers INTERFACE "${HIKARI_RUST_INCLUDE_DIR}"
    "${CMAKE_CURRENT_SOURCE_DIR}/bridges/foundation/include")
add_dependencies(hikari_rust_headers cargo-build_hikari_app_rs)

if(NOT BUILD_TESTING)
    return()
endif()

cxx_qt_import_crate(MANIFEST_PATH "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml" CRATES hikari-qt-qualification FROZEN
    QMAKE "$<TARGET_FILE:Qt6::qmake>" QT_MODULES Qt6::Core Qt6::Gui Qt6::Qml Qt6::Quick)
cxx_qt_import_qml_module(hikari_qt_qualification_qml URI Hikari.QtQualification
    SOURCE_CRATE hikari_qt_qualification)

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
add_test(NAME rust.qml-cache-reads-current-types
    COMMAND "${CMAKE_COMMAND}" "-DWORKSPACE=${workspace}" "-DCARGO=${Rust_CARGO_CACHED}"
        "-DSCRATCH=${CMAKE_CURRENT_BINARY_DIR}/qml-cache-check" -P "${CMAKE_CURRENT_SOURCE_DIR}/check_qml_cache.cmake")
set_tests_properties(rust.nextest rust.clippy rust.fmt rust.deny rust.qml-cache-reads-current-types PROPERTIES
    ENVIRONMENT_MODIFICATION "${cargo_environment}")
set_tests_properties(rust.nextest rust.clippy rust.qml-cache-reads-current-types PROPERTIES
    RESOURCE_LOCK rust-test-target TIMEOUT 600)
set_tests_properties(rust.nextest rust.clippy rust.fmt rust.deny rust.unsafe-only-in-bridges
    rust.qml-cache-reads-current-types PROPERTIES LABELS rust)
set_tests_properties(rust.fmt rust.deny rust.unsafe-only-in-bridges PROPERTIES TIMEOUT 60)
