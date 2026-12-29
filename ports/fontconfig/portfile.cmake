vcpkg_from_gitlab(
    GITLAB_URL https://gitlab.freedesktop.org
    OUT_SOURCE_PATH SOURCE_PATH
    REPO fontconfig/fontconfig
    REF ${VERSION}
    SHA512 b3503cd7d56229ff80accae214b6e39335cb6724a36b28ca357bdd3ca749dcfb6bdda7eafe0a14b68b5fe1878bd1c363ae4526ca2aca00e9d1fb6f8fa7638282
    HEAD_REF master
    PATCHES
        no-etc-symlinks.patch
        meson-1.9.patch # MUST KILL: drop once the vcpkg baseline's vcpkg-tool-meson reaches 1.11
)

set(options "")
if("iconv" IN_LIST FEATURES)
    list(APPEND options "-Diconv=enabled")
else()
    list(APPEND options "-Diconv=disabled")
endif()

vcpkg_configure_meson(
    SOURCE_PATH "${SOURCE_PATH}"
    OPTIONS
        ${options}
        -Dnls=disabled
        -Dtools=disabled
        -Ddoc=disabled
        -Dcache-build=disabled
        -Dxml-backend=expat
        -Dtests=disabled
    ADDITIONAL_BINARIES
        "gperf = ['${CURRENT_HOST_INSTALLED_DIR}/tools/gperf/gperf${VCPKG_HOST_EXECUTABLE_SUFFIX}']"
)

# https://www.freedesktop.org/software/fontconfig/fontconfig-user.html
# Adding OPTIONS for e.g. baseconfig-dir etc. won't work since meson will try to install into those dirs!
# Since adding OPTIONS does not work use a replacement in the generated config.h instead
set(configfile "${CURRENT_BUILDTREES_DIR}/${TARGET_TRIPLET}-rel/meson-config.h")
vcpkg_replace_string("${configfile}" "${CURRENT_PACKAGES_DIR}" "")

vcpkg_install_meson(ADD_BIN_TO_PATH)

vcpkg_copy_pdbs()
vcpkg_fixup_pkgconfig()

# Make path to cache in fonts.conf relative
set(_file "${CURRENT_PACKAGES_DIR}/etc/fonts/fonts.conf")
if(EXISTS "${_file}")
    vcpkg_replace_string("${_file}" "${CURRENT_PACKAGES_DIR}/var/cache/fontconfig" "./../../var/cache/fontconfig" IGNORE_UNCHANGED)
endif()

file(REMOVE_RECURSE "${CURRENT_PACKAGES_DIR}/debug/var"
                    "${CURRENT_PACKAGES_DIR}/debug/share"
                    "${CURRENT_PACKAGES_DIR}/debug/etc"
                    "${CURRENT_PACKAGES_DIR}/var")

vcpkg_install_copyright(FILE_LIST "${SOURCE_PATH}/COPYING")
