add_library(hikari_perf_harness STATIC perf_harness.cpp generated_scripts.cpp)
target_include_directories(hikari_perf_harness PUBLIC .)

set(hikari_heap_counter_flags
    "${CMAKE_C_FLAGS} ${CMAKE_CXX_FLAGS} ${CMAKE_EXE_LINKER_FLAGS} ${CMAKE_CXX_FLAGS_DEBUG} ${CMAKE_CXX_FLAGS_RELEASE} ${CMAKE_CXX_FLAGS_RELWITHDEBINFO}")
string(REGEX MATCH "[-/]fsanitize=([^ ]*(address|thread|memory))" hikari_has_alloc_sanitizer
             "${hikari_heap_counter_flags}")
set(hikari_enable_heap_counter OFF)
if(NOT hikari_has_alloc_sanitizer)
    if(WIN32)
        set(hikari_enable_heap_counter ON)
    elseif(UNIX AND NOT APPLE)
        include(CheckSymbolExists)
        check_symbol_exists(__GLIBC__ "features.h" HIKARI_HAS_GLIBC)
        if(HIKARI_HAS_GLIBC)
            set(hikari_enable_heap_counter ON)
        endif()
    endif()
endif()

if(hikari_enable_heap_counter)
    # OBJECT library so -Wl,--exclude-libs,ALL (from hikari_backends) cannot hide malloc from libstdc++.so.6.
    add_library(hikari_perf_heap_counter OBJECT heap_counter.cpp)
    target_include_directories(hikari_perf_heap_counter PUBLIC .)
    target_compile_definitions(hikari_perf_heap_counter PUBLIC HIKARI_PERF_HEAP_COUNTER=1)
    if(UNIX AND NOT APPLE)
        target_link_libraries(hikari_perf_heap_counter INTERFACE ${CMAKE_DL_LIBS})
        target_link_options(hikari_perf_heap_counter INTERFACE
            -Wl,--export-dynamic-symbol=malloc
            -Wl,--export-dynamic-symbol=calloc
            -Wl,--export-dynamic-symbol=realloc
            -Wl,--export-dynamic-symbol=reallocarray
            -Wl,--export-dynamic-symbol=free
            -Wl,--export-dynamic-symbol=free_sized
            -Wl,--export-dynamic-symbol=free_aligned_sized
            -Wl,--export-dynamic-symbol=cfree
            -Wl,--export-dynamic-symbol=malloc_usable_size
            -Wl,--export-dynamic-symbol=posix_memalign
            -Wl,--export-dynamic-symbol=aligned_alloc
            -Wl,--export-dynamic-symbol=memalign
            -Wl,--export-dynamic-symbol=valloc
            -Wl,--export-dynamic-symbol=pvalloc)
    endif()
endif()

add_library(hikari_perf_fresh STATIC fresh_run.cpp)
target_link_libraries(hikari_perf_fresh PUBLIC hikari_perf_harness PRIVATE Qt6::Core)
