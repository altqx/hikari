add_library(hikari_perf_harness STATIC perf_harness.cpp generated_scripts.cpp)
target_include_directories(hikari_perf_harness PUBLIC .)

add_library(hikari_perf_fresh STATIC fresh_run.cpp)
target_link_libraries(hikari_perf_fresh PUBLIC hikari_perf_harness PRIVATE Qt6::Core)
