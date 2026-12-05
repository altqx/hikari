#include "hikari/backends/process_metrics.h"

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <psapi.h>
#else
#include <fstream>
#include <string>
#include <unistd.h>
#endif

namespace hikari::backends {

#ifndef _WIN32
namespace {

void readKilobytes(const std::string &path, const char *key, std::int64_t &bytes)
{
    std::ifstream in(path);
    std::string field;
    while (in >> field) {
        if (field == key) {
            std::int64_t kb = 0;
            in >> kb;
            bytes = kb * 1024;
            return;
        }
        in.ignore(4096, '\n');
    }
}

}
#endif

ProcessMemory processMemory(std::int64_t pid)
{
    ProcessMemory memory;
    if (pid <= 0)
        return memory;
#ifdef _WIN32
    HANDLE process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, static_cast<DWORD>(pid));
    if (!process)
        return memory;
    PROCESS_MEMORY_COUNTERS_EX counters{};
    if (GetProcessMemoryInfo(process, reinterpret_cast<PROCESS_MEMORY_COUNTERS *>(&counters), sizeof counters)) {
        memory.residentBytes = static_cast<std::int64_t>(counters.WorkingSetSize);
        memory.peakResidentBytes = static_cast<std::int64_t>(counters.PeakWorkingSetSize);
        memory.privateBytes = static_cast<std::int64_t>(counters.PrivateUsage);
    }
    CloseHandle(process);
#else
    const std::string proc = "/proc/" + std::to_string(pid);
    readKilobytes(proc + "/status", "VmRSS:", memory.residentBytes);
    readKilobytes(proc + "/status", "VmHWM:", memory.peakResidentBytes);
    readKilobytes(proc + "/smaps_rollup", "Pss:", memory.privateBytes);
#endif
    return memory;
}

std::int64_t currentProcessId()
{
#ifdef _WIN32
    return static_cast<std::int64_t>(GetCurrentProcessId());
#else
    return static_cast<std::int64_t>(getpid());
#endif
}

}
