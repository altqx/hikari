#include "hikari/application/perf_trace.h"

#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <mutex>
#include <string>
#include <utility>

namespace hikari::application::perf_trace {

namespace {

#ifdef _WIN32
constexpr const char *kAppend = "ab";
#else
constexpr const char *kAppend = "abe";
#endif

struct Sink {
    std::FILE *file = nullptr;
    std::mutex lock;
    std::string afterEvent;
    std::function<void()> afterThen;

    Sink()
    {
        if (const char *path = std::getenv(kFileVariable); path && *path)
            file = std::fopen(path, kAppend);
    }
};

Sink &sink()
{
    static Sink instance;
    return instance;
}

}

bool enabled()
{
    return sink().file != nullptr;
}

void mark(std::string_view event, std::string_view detail)
{
    Sink &s = sink();
    if (!s.file)
        return;
    const auto ns = std::chrono::duration_cast<std::chrono::nanoseconds>(
                        std::chrono::steady_clock::now().time_since_epoch())
                        .count();
    std::function<void()> then;
    {
        std::lock_guard guard(s.lock);
        std::fprintf(s.file, "%.*s %lld", int(event.size()), event.data(), static_cast<long long>(ns));
        if (!detail.empty())
            std::fprintf(s.file, " %.*s", int(detail.size()), detail.data());
        std::fputc('\n', s.file);
        std::fflush(s.file);
        if (s.afterThen && event == s.afterEvent)
            then = std::exchange(s.afterThen, {});
    }
    if (then)
        then();
}

void markWithWallClock(std::string_view event)
{
    if (!enabled())
        return;
    const auto wall = std::chrono::duration_cast<std::chrono::nanoseconds>(
                          std::chrono::system_clock::now().time_since_epoch())
                          .count();
    mark(event, "wall=" + std::to_string(wall));
}

void after(std::string event, std::function<void()> then)
{
    Sink &s = sink();
    std::lock_guard guard(s.lock);
    s.afterEvent = std::move(event);
    s.afterThen = std::move(then);
}

}
