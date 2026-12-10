#pragma once

#include <chrono>
#include <cstdint>
#include <functional>
#include <map>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace hikari::perf {

struct RunStats {
    std::size_t operations = 0;
    double p50Us = 0, p95Us = 0, p99Us = 0, maxUs = 0, meanUs = 0;
};

// Minimums: warm (W) workloads warm up for 10 s; 1,000 timed operations across all runs.
inline constexpr std::chrono::milliseconds kWarmWarmup{10'000};
inline constexpr std::size_t kMinimumOperations = 1'000;

// The heap pass gives heaptrack a fixed operation count: one run, no warmup, kHeapPassOperations operations.
inline constexpr std::size_t kHeapPassOperations = 20;

struct BenchmarkResult {
    std::string name;
    std::chrono::milliseconds warmup{0};
    std::vector<RunStats> runs;
    double p95SpreadPercent = 0; // (max p95 - min p95) / min p95 across runs
    // One-shot readings, such as resident MiB after N steps; written as "observations".
    std::map<std::string, double> observations;
    std::optional<std::uint64_t> heapPeakBytes;
    std::string heapPeakScope;
};

struct BenchmarkSpec {
    std::string name;
    int runs = 5;
    std::size_t operationsPerRun = 200;
    std::chrono::milliseconds warmup = kWarmWarmup;
    std::function<void()> operation;
    // Runs untimed before each operation, warmup included.
    std::function<void()> before = {};
    std::size_t heapPassOperations = kHeapPassOperations;
};

// Nearest-rank percentile of sorted samples (p in (0, 100]).
double nearestRank(const std::vector<double> &sortedSamples, double p);

// Throws std::invalid_argument when the spec is below the contract minimums.
BenchmarkResult run(const BenchmarkSpec &spec);

struct PassOptions {
    bool heapPass = false;
    std::string only;
    bool wants(std::string_view workload) const { return only.empty() || only == workload; }
};

// Removes `--heap-pass` and `--only NAME` from args; nullopt when `--only` has no name.
std::optional<PassOptions> takePassOptions(std::vector<std::string> &args);

// `spec` as the pass runs it: unchanged, or in the heap pass's fixed shape (exempt from the contract minimums).
BenchmarkResult run(const BenchmarkSpec &spec, const PassOptions &pass);

// One run's nearest-rank statistics, for runs whose samples are not timed operations (frame intervals).
RunStats statsOf(std::vector<double> samplesUs);
double p95SpreadPercent(const std::vector<RunStats> &runs);

// One line of a HIKARISUB_PERF_TRACE file: "<event> <steady-clock ns>[ key=value ...]".
struct TraceEvent {
    std::string name;
    std::int64_t ns = 0;
    std::map<std::string, std::int64_t> values;
};

std::vector<TraceEvent> parseTrace(std::string_view text);
std::vector<TraceEvent> readTrace(const std::string &path);
const TraceEvent *firstEvent(const std::vector<TraceEvent> &trace, std::string_view name);

struct Distribution {
    std::size_t samples = 0;
    double p50 = 0, p95 = 0, max = 0;
};

Distribution distributionOf(std::vector<double> samples);

// Contract C/W rule: startup and open take 20 independent fresh-process samples.
inline constexpr int kMinimumFreshSamples = 20;

struct SpanResult {
    std::string from, to;
    Distribution ms;
};

struct FreshResult {
    std::string name;
    std::size_t failures = 0;
    std::vector<SpanResult> spans;
    std::string memoryEvent;
    Distribution residentMiB, peakResidentMiB, privateMiB;
    // Samples taken inside one running process (W) rather than one fresh process each.
    bool inProcess = false;
    std::map<std::string, double> observations;
};

struct HostIdentity {
    std::string cpu;
    unsigned logicalCores = 0;
    std::string os;
    std::string compiler;
    std::string fingerprint() const;
};

HostIdentity currentHost();

// `referenceHostsPath` holds a JSON array of fingerprints; a missing or empty list calibrates no host.
bool isCalibrated(const HostIdentity &host, const std::string &referenceHostsPath);

bool writeReport(const std::string &path, const HostIdentity &host, bool calibrated,
                 const std::vector<BenchmarkResult> &results, const std::vector<FreshResult> &fresh = {});

}
