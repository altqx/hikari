#pragma once

#include <functional>
#include <string>
#include <string_view>

namespace hikari::application::perf_trace {

// HIKARISUB_PERF_TRACE names a file; each mark appends one line, "<event> <steady-clock ns>[ <detail>]".
// Unset, a mark costs one branch.
inline constexpr const char *kFileVariable = "HIKARISUB_PERF_TRACE";

bool enabled();
void mark(std::string_view event, std::string_view detail = {});
// Adds "wall=<system-clock ns>", so a runner that can't read the steady clock places its spawn on it.
void markWithWallClock(std::string_view event);
// Runs `then` once, after the first mark of `event` is written.
void after(std::string event, std::function<void()> then);

}
