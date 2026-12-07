#   cmake -DNM=<nm> -DBINARIES=<a;b> -P check_helper_libraries.cmake
# A helper that reaches hikari_api or hikari_application at link time carries them whole; see the -lstdc++ option on
# hikari_app_rs.
cmake_minimum_required(VERSION 3.28)
foreach(required NM BINARIES)
    if(NOT ${required})
        message(FATAL_ERROR "${required} is required")
    endif()
endforeach()

set(failures "")
foreach(binary IN LISTS BINARIES)
    get_filename_component(name "${binary}" NAME)
    execute_process(COMMAND "${NM}" -C --defined-only "${binary}" OUTPUT_VARIABLE defined ERROR_VARIABLE error
        RESULT_VARIABLE result)
    if(NOT result EQUAL 0)
        message(FATAL_ERROR "${NM} -C --defined-only ${binary} failed: ${error}")
    endif()
    foreach(library api application)
        if(defined MATCHES "\n[0-9a-f]+ [A-Za-z] (hikari::${library}::[^\n]*)")
            string(APPEND failures "\n  ${name} defines hikari::${library} code, e.g. ${CMAKE_MATCH_1}")
        endif()
    endforeach()
endforeach()

if(failures)
    message(FATAL_ERROR "Helpers must not carry hikari_api or hikari_application:${failures}")
endif()
message(STATUS "No hikari_api or hikari_application code in: ${BINARIES}")
