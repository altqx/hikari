#pragma once

#include <cstdint>

namespace hikari::perf {

enum class HeapCounterMode {
    Off,
    Process,
    CppOnly,
};

inline const char *heapPeakScopeName(HeapCounterMode mode)
{
    switch (mode) {
    case HeapCounterMode::Process: return "process";
    case HeapCounterMode::CppOnly: return "cpp-only";
    case HeapCounterMode::Off: break;
    }
    return "";
}

#if defined(HIKARI_PERF_HEAP_COUNTER)

HeapCounterMode heapCounterMode();
// Enables heap byte counting for `--heap-pass` and zeroes live and peak counters.
void startHeapCounting();
void stopHeapCounting();
// Resets the high-water mark to the current live heap bytes (call after workload setup).
void resetHeapPeak();
std::uint64_t heapCurrentBytes();
std::uint64_t heapPeakBytes();

#else

inline HeapCounterMode heapCounterMode()
{
    return HeapCounterMode::Off;
}
inline void startHeapCounting() {}
inline void stopHeapCounting() {}
inline void resetHeapPeak() {}
inline std::uint64_t heapCurrentBytes()
{
    return 0;
}
inline std::uint64_t heapPeakBytes()
{
    return 0;
}

#endif

}
