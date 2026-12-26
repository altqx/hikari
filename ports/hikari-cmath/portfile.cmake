# core-math/ is CORE-MATH 441f0ee772d5643ff21b223ebdaf320505302694
# (https://gitlab.inria.fr/core-math/core-math, src/binary64) with these changes:
# "ul" and "l" constants are "ull" and "ll", because long has 32 bits on Windows,
# and pow and atan2 return the nearest value where upstream ends the program.
set(options "")
if(VCPKG_TARGET_IS_WINDOWS AND NOT VCPKG_TARGET_IS_MINGW)
    # cl has neither the GCC builtins nor __int128 that CORE-MATH needs.
    set(clang_cl_paths
        "$ENV{VCINSTALLDIR}/Tools/Llvm/x64/bin"
        "$ENV{VCINSTALLDIR}/Tools/Llvm/bin"
        "$ENV{ProgramFiles}/LLVM/bin"
    )
    if("$ENV{PROCESSOR_ARCHITECTURE}" STREQUAL "ARM64" OR "$ENV{PROCESSOR_ARCHITEW6432}" STREQUAL "ARM64")
        list(PREPEND clang_cl_paths "$ENV{VCINSTALLDIR}/Tools/Llvm/ARM64/bin")
    endif()
    find_program(CLANG_CL clang-cl
        PATHS ${clang_cl_paths}
    )
    if(NOT CLANG_CL)
        vcpkg_find_acquire_program(CLANG)
        get_filename_component(clang_dir "${CLANG}" DIRECTORY)
        set(CLANG_CL "${clang_dir}/clang-cl.exe")
    endif()
    message(STATUS "hikari-cmath builds with ${CLANG_CL}")
    list(APPEND options "-DCMAKE_C_COMPILER=${CLANG_CL}")
endif()

vcpkg_cmake_configure(
    SOURCE_PATH "${CMAKE_CURRENT_LIST_DIR}"
    OPTIONS
        ${options}
)
vcpkg_cmake_install()
vcpkg_copy_pdbs()

file(READ "${CMAKE_CURRENT_LIST_DIR}/vcpkg.json" manifest)
string(JSON VERSION GET "${manifest}" version-date)
set(LIBM "")
if(NOT VCPKG_TARGET_IS_WINDOWS)
    set(LIBM "-lm")
endif()
configure_file("${CMAKE_CURRENT_LIST_DIR}/hikari-cmath.pc.in" "${CURRENT_PACKAGES_DIR}/lib/pkgconfig/hikari-cmath.pc" @ONLY)
if(NOT VCPKG_BUILD_TYPE)
    configure_file("${CMAKE_CURRENT_LIST_DIR}/hikari-cmath.pc.in" "${CURRENT_PACKAGES_DIR}/debug/lib/pkgconfig/hikari-cmath.pc" @ONLY)
endif()
vcpkg_fixup_pkgconfig()

file(REMOVE_RECURSE "${CURRENT_PACKAGES_DIR}/debug/include")
vcpkg_install_copyright(FILE_LIST
    "${CMAKE_CURRENT_LIST_DIR}/core-math/LICENSE"
    "${CMAKE_CURRENT_LIST_DIR}/musl/LICENSE"
)
