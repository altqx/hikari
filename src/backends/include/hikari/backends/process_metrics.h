#pragma once

#include <cstdint>

namespace hikari::backends {

struct ProcessMemory {
    std::int64_t residentBytes = 0;
    std::int64_t peakResidentBytes = 0;
    // Linux: the proportional set size (PSS). Windows: private bytes.
    std::int64_t privateBytes = 0;
};

// Zeros for whatever the process doesn't let us read.
ProcessMemory processMemory(std::int64_t pid);
std::int64_t currentProcessId();

}
