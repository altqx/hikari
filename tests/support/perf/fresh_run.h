#pragma once

#include "perf_harness.h"

#include <chrono>
#include <functional>
#include <string>
#include <utility>
#include <vector>

namespace hikari::perf {

struct FreshCommand {
    std::string program;
    std::vector<std::string> arguments;
    // Set on top of the runner's own environment.
    std::vector<std::pair<std::string, std::string>> environment;
};

// The runner marks "spawn" in each sample's trace right before it starts the process.
inline constexpr const char *kSpawnEvent = "spawn";

struct FreshSpec {
    std::string name;
    int samples = kMinimumFreshSamples;
    // A check that reports only how many samples failed, with no distribution, may go lower.
    int minimumSamples = kMinimumFreshSamples;
    // Unmeasured runs first, for W: caches primed once. They get negative sample numbers.
    int primingRuns = 0;
    // Called once per sample, before "spawn"; anything it prepares stays out of the measurement.
    std::function<FreshCommand(int sample)> command;
    std::vector<std::pair<std::string, std::string>> spans;
    // A "memory.<event>" line with rss=, peak= and private= values, or empty.
    std::string memoryEvent;
    std::chrono::milliseconds timeout{120'000};
    // Each sample keeps its trace and output here as <name>-<sample>.trace and .log.
    std::string traceFolder;
};

// Throws std::invalid_argument below minimumSamples. A sample that times out, exits non-zero or
// misses a span's event counts as a failure and adds no numbers; so does a failed priming run.
FreshResult runFresh(const FreshSpec &spec);

}
