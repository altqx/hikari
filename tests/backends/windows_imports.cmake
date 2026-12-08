foreach(var CLASSIFIER WORK)
    if(NOT DEFINED ${var})
        message(FATAL_ERROR "windows_imports: ${var} is required")
    endif()
endforeach()
include("${CLASSIFIER}")
file(REMOVE_RECURSE "${WORK}")
file(MAKE_DIRECTORY "${WORK}/System32")
file(TOUCH "${WORK}/System32/KERNEL32.dll")

set(imports
    KERNEL32.dll
    api-ms-win-core-synch-l1-2-0.dll
    API-MS-WIN-CORE-SYNCH-L1-2-0.DLL
    ext-ms-win-ntuser-window-l1-1-0.dll
    api-ms-win-crt-runtime-l1-1-0.dll
    VCRUNTIME140.dll
    MSVCP140_1.dll
    zlib1.dll
    api-ms-win.dll
    my-api-ms-win-core-synch-l1-2-0.dll)
hikari_sort_windows_imports("${imports}" "${WORK}/System32" os runtime problems)

set(failures "")
macro(expect what actual expected)
    if(NOT "${actual}" STREQUAL "${expected}")
        list(APPEND failures "${what}: got [${actual}], expected [${expected}]")
    endif()
endmacro()
expect("operating-system libraries" "${os}"
    "KERNEL32.dll;api-ms-win-core-synch-l1-2-0.dll;API-MS-WIN-CORE-SYNCH-L1-2-0.DLL;ext-ms-win-ntuser-window-l1-1-0.dll;api-ms-win-crt-runtime-l1-1-0.dll")
expect("compiler runtime" "${runtime}" "VCRUNTIME140.dll;MSVCP140_1.dll")
expect("problems" "${problems}"
    "dynamic dependency zlib1.dll is not an operating-system library;dynamic dependency api-ms-win.dll is not an operating-system library;dynamic dependency my-api-ms-win-core-synch-l1-2-0.dll is not an operating-system library")
if(failures)
    list(JOIN failures "\n  " text)
    message(FATAL_ERROR "FAIL: Windows imports sorted wrongly:\n  ${text}")
endif()
message(STATUS "PASS: API sets are operating-system libraries; zlib1.dll is not")
