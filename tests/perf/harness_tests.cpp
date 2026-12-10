#include "fresh_run.h"
#include "heap_counter.h"
#include "perf_harness.h"

#include <gtest/gtest.h>

#include <cstdlib>
#include <fstream>
#include <new>
#include <sstream>
#include <stdexcept>
#include <string>
#include <vector>

#if defined(__GLIBC__)
#include <malloc.h>
#endif

using namespace hikari;

TEST(PerfHarness, NearestRankPercentiles)
{
    const std::vector<double> samples{1, 2, 3, 4, 5, 6, 7, 8, 9, 10};
    EXPECT_EQ(perf::nearestRank(samples, 50), 5);
    EXPECT_EQ(perf::nearestRank(samples, 95), 10);
    EXPECT_EQ(perf::nearestRank(samples, 10), 1);
    EXPECT_EQ(perf::nearestRank({}, 95), 0);
}

TEST(PerfHarness, RejectsSpecsBelowContractMinimums)
{
    int calls = 0;
    EXPECT_THROW(perf::run({"short", 5, 199, perf::kWarmWarmup, [&] { ++calls; }}), std::invalid_argument);
    EXPECT_THROW(perf::run({"cold", 5, 200, std::chrono::milliseconds(500), [&] { ++calls; }}),
                 std::invalid_argument);
    EXPECT_EQ(calls, 0);
}

TEST(PerfHarness, HeapPassRunsAFixedCountWithoutWarmupOrMinimums)
{
    int befores = 0;
    int calls = 0;
    std::vector<std::string> args{"report.json", "--heap-pass", "hosts.json"};
    const auto pass = perf::takePassOptions(args);
    ASSERT_TRUE(pass);
    EXPECT_TRUE(pass->heapPass);
    EXPECT_EQ(args, (std::vector<std::string>{"report.json", "hosts.json"}));
    const auto result = perf::run({"short", 5, 199, perf::kWarmWarmup, [&] { ++calls; }, [&] { ++befores; }}, *pass);
    EXPECT_EQ(calls, static_cast<int>(perf::kHeapPassOperations));
    EXPECT_EQ(befores, calls);
    ASSERT_EQ(result.runs.size(), 1u);
    EXPECT_EQ(result.runs[0].operations, perf::kHeapPassOperations);
    EXPECT_EQ(result.warmup.count(), 0);
    int customCalls = 0;
    const auto custom =
        perf::run({"custom", 5, 199, perf::kWarmWarmup, [&] { ++customCalls; }, {}, 7}, *pass);
    EXPECT_EQ(customCalls, 7);
    ASSERT_EQ(custom.runs.size(), 1u);
    EXPECT_EQ(custom.runs[0].operations, 7u);
    EXPECT_THROW(perf::run({"short", 5, 199, perf::kWarmWarmup, [&] { ++calls; }}, perf::PassOptions{}),
                 std::invalid_argument);
}

TEST(PerfHarness, HeapPeakResetsAfterSetup)
{
    if (perf::heapCounterMode() == perf::HeapCounterMode::Off)
        GTEST_SKIP() << "heap counter disabled in this build";
    constexpr std::size_t kMiB = 1024u * 1024u;
    volatile unsigned char sink = 0;
    const auto touch = [&](unsigned char *data, std::size_t size, unsigned char value) {
        data[0] = value;
        data[size - 1] = value;
        sink = static_cast<unsigned char>(sink ^ data[0] ^ data[size - 1]);
    };
    struct StopGuard {
        ~StopGuard() { perf::stopHeapCounting(); }
    } stopGuard;

    perf::startHeapCounting();
    std::vector<unsigned char> retained(kMiB);
    touch(retained.data(), retained.size(), 1);
    {
        std::vector<unsigned char> setupSpike(8 * kMiB);
        touch(setupSpike.data(), setupSpike.size(), 2);
    }
    const std::uint64_t peakAfterSetup = perf::heapPeakBytes();
    const std::uint64_t currentAfterSetup = perf::heapCurrentBytes();

    perf::resetHeapPeak();
    const std::uint64_t peakAfterReset = perf::heapPeakBytes();
    const std::uint64_t currentAfterReset = perf::heapCurrentBytes();

    {
        std::vector<unsigned char> workload(2 * kMiB);
        touch(workload.data(), workload.size(), 3);
    }
    const std::uint64_t peakAfterWorkload = perf::heapPeakBytes();
    const std::uint64_t currentAfterWorkload = perf::heapCurrentBytes();
    perf::stopHeapCounting();

    EXPECT_GE(peakAfterSetup, 9 * kMiB);
    EXPECT_GE(currentAfterSetup, kMiB);
    EXPECT_LT(currentAfterSetup, 4 * kMiB);
    EXPECT_EQ(peakAfterReset, currentAfterReset);
    EXPECT_GE(peakAfterReset, kMiB);
    EXPECT_LT(peakAfterReset, 4 * kMiB);
    EXPECT_GE(peakAfterWorkload, 3 * kMiB);
    EXPECT_LT(peakAfterWorkload, 8 * kMiB);
    EXPECT_GE(currentAfterWorkload, kMiB);
    EXPECT_LT(currentAfterWorkload, 4 * kMiB);

    const std::string reportPath = testing::TempDir() + "/perf-heap-report.json";
    perf::BenchmarkResult withPeak{"with_peak", std::chrono::milliseconds(0), {}, 0, {}, std::uint64_t{84'531'200},
                                   "cpp-only"};
    perf::BenchmarkResult withoutPeak{"without_peak", std::chrono::milliseconds(0), {}, 0, {}};
    ASSERT_TRUE(perf::writeReport(reportPath, perf::HostIdentity{"cpu", 4, "os", "cc"}, false, {withPeak, withoutPeak}));
    std::ifstream in(reportPath);
    std::stringstream text;
    text << in.rdbuf();
    const auto first = text.str().find("\"heapPeakBytes\"");
    ASSERT_NE(first, std::string::npos);
    EXPECT_NE(text.str().find("\"heapPeakBytes\": 84531200"), std::string::npos);
    EXPECT_NE(text.str().find("\"heapPeakScope\": \"cpp-only\""), std::string::npos);
    EXPECT_EQ(text.str().find("\"heapPeakBytes\"", first + 1), std::string::npos);
}

TEST(PerfHarness, AlignedAllocReturnsToBaselineOnFree)
{
    const auto mode = perf::heapCounterMode();
    if (mode == perf::HeapCounterMode::Off)
        GTEST_SKIP() << "heap counter disabled in this build";
    constexpr std::size_t kMiB = 1024u * 1024u;
    volatile unsigned char sink = 0;
    const auto touch = [&](void *ptr, std::size_t size, unsigned char value) {
        auto *data = static_cast<unsigned char *>(ptr);
        data[0] = value;
        data[size - 1] = value;
        sink = static_cast<unsigned char>(sink ^ data[0] ^ data[size - 1]);
    };
    struct StopGuard {
        ~StopGuard() { perf::stopHeapCounting(); }
    } stopGuard;

    perf::startHeapCounting();
    const std::uint64_t baseline = perf::heapCurrentBytes();
#if defined(__GLIBC__)
    if (mode == perf::HeapCounterMode::Process) {
        void *pm = nullptr;
        ASSERT_EQ(posix_memalign(&pm, 256, 2 * kMiB), 0);
        ASSERT_NE(pm, nullptr);
        touch(pm, 2 * kMiB, 1);
        const std::uint64_t duringPm = perf::heapCurrentBytes();
        std::free(pm);
        const std::uint64_t afterPm = perf::heapCurrentBytes();

        void *aa = std::aligned_alloc(4096, 2 * kMiB);
        ASSERT_NE(aa, nullptr);
        touch(aa, 2 * kMiB, 2);
        const std::uint64_t duringAa = perf::heapCurrentBytes();
        std::free(aa);
        const std::uint64_t afterAa = perf::heapCurrentBytes();

        void *ma = memalign(512, 2 * kMiB);
        ASSERT_NE(ma, nullptr);
        touch(ma, 2 * kMiB, 3);
        const std::uint64_t duringMa = perf::heapCurrentBytes();
        std::free(ma);
        const std::uint64_t afterMa = perf::heapCurrentBytes();
        const std::uint64_t peak = perf::heapPeakBytes();
        perf::stopHeapCounting();

        EXPECT_GE(duringPm, baseline + 2 * kMiB);
        EXPECT_EQ(afterPm, baseline);
        EXPECT_GE(duringAa, baseline + 2 * kMiB);
        EXPECT_EQ(afterAa, baseline);
        EXPECT_GE(duringMa, baseline + 2 * kMiB);
        EXPECT_EQ(afterMa, baseline);
        EXPECT_GE(peak, baseline + 2 * kMiB);
        return;
    }
#endif
    void *aligned = ::operator new(2 * kMiB, std::align_val_t{256});
    ASSERT_NE(aligned, nullptr);
    touch(aligned, 2 * kMiB, 4);
    const std::uint64_t duringAligned = perf::heapCurrentBytes();
    ::operator delete(aligned, std::align_val_t{256});
    const std::uint64_t afterAligned = perf::heapCurrentBytes();
    const std::uint64_t peak = perf::heapPeakBytes();
    perf::stopHeapCounting();

    EXPECT_GE(duringAligned, baseline + 2 * kMiB);
    EXPECT_EQ(afterAligned, baseline);
    EXPECT_GE(peak, baseline + 2 * kMiB);
}

TEST(PerfHarness, ReallocTracksGrowAndShrink)
{
    if (perf::heapCounterMode() != perf::HeapCounterMode::Process)
        GTEST_SKIP() << "realloc interposition is active on Linux glibc only";
    constexpr std::size_t kMiB = 1024u * 1024u;
    volatile unsigned char sink = 0;
    const auto touch = [&](void *ptr, std::size_t size, unsigned char value) {
        auto *data = static_cast<unsigned char *>(ptr);
        data[0] = value;
        data[size - 1] = value;
        sink = static_cast<unsigned char>(sink ^ data[0] ^ data[size - 1]);
    };
    struct StopGuard {
        ~StopGuard() { perf::stopHeapCounting(); }
    } stopGuard;

    perf::startHeapCounting();
    const std::uint64_t baseline = perf::heapCurrentBytes();
    void *raw = std::malloc(kMiB);
    ASSERT_NE(raw, nullptr);
    touch(raw, kMiB, 1);
    const std::uint64_t afterAlloc = perf::heapCurrentBytes();

    void *grown = std::realloc(raw, 5 * kMiB);
    ASSERT_NE(grown, nullptr);
    touch(grown, 5 * kMiB, 2);
    const std::uint64_t afterGrow = perf::heapCurrentBytes();
    const std::uint64_t peakAfterGrow = perf::heapPeakBytes();

    void *shrunk = std::realloc(grown, kMiB);
    ASSERT_NE(shrunk, nullptr);
    touch(shrunk, kMiB, 3);
    const std::uint64_t afterShrink = perf::heapCurrentBytes();
    const std::uint64_t peakAfterShrink = perf::heapPeakBytes();

    std::free(shrunk);
    const std::uint64_t afterFree = perf::heapCurrentBytes();
    perf::stopHeapCounting();

    EXPECT_GE(afterAlloc, baseline + kMiB);
    EXPECT_GE(afterGrow, baseline + 5 * kMiB);
    EXPECT_GE(peakAfterGrow, baseline + 5 * kMiB);
    EXPECT_GE(afterShrink, baseline + kMiB);
    EXPECT_LT(afterShrink, baseline + 3 * kMiB);
    EXPECT_EQ(peakAfterShrink, peakAfterGrow);
    EXPECT_EQ(afterFree, baseline);
}

TEST(PerfHarness, OnlyPicksOneWorkloadByName)
{
    std::vector<std::string> args{"report.json", "hosts.json", "--only", "core.ass_load.50k_lines", "--history-commits",
                                  "10"};
    const auto pass = perf::takePassOptions(args);
    ASSERT_TRUE(pass);
    EXPECT_FALSE(pass->heapPass);
    EXPECT_TRUE(pass->wants("core.ass_load.50k_lines"));
    EXPECT_FALSE(pass->wants("core.ass_save.50k_lines"));
    EXPECT_EQ(args, (std::vector<std::string>{"report.json", "hosts.json", "--history-commits", "10"}));
    EXPECT_TRUE(perf::PassOptions{}.wants("anything"));
    std::vector<std::string> missing{"report.json", "--only"};
    EXPECT_FALSE(perf::takePassOptions(missing));
    std::vector<std::string> flag{"report.json", "--only", "--heap-pass"};
    EXPECT_FALSE(perf::takePassOptions(flag));
}

TEST(PerfTrace, ReadsEventsTimesAndValues)
{
    const auto trace = perf::parseTrace("spawn 100\n"
                                        "first_frame 2500\n"
                                        "memory.first_frame 2600 rss=4096 peak=8192 private=1024\n"
                                        "torn\n"
                                        "first_frame 9000\n");
    ASSERT_EQ(trace.size(), 4u);
    const auto *frame = perf::firstEvent(trace, "first_frame");
    ASSERT_NE(frame, nullptr);
    EXPECT_EQ(frame->ns, 2500);
    const auto *memory = perf::firstEvent(trace, "memory.first_frame");
    ASSERT_NE(memory, nullptr);
    EXPECT_EQ(memory->values.at("rss"), 4096);
    EXPECT_EQ(memory->values.at("peak"), 8192);
    EXPECT_EQ(memory->values.at("private"), 1024);
    EXPECT_EQ(perf::firstEvent(trace, "torn"), nullptr);
}

TEST(PerfTrace, DistributionUsesNearestRank)
{
    std::vector<double> samples;
    for (int i = 20; i >= 1; --i)
        samples.push_back(i);
    const auto d = perf::distributionOf(samples);
    EXPECT_EQ(d.samples, 20u);
    EXPECT_EQ(d.p50, 10);
    EXPECT_EQ(d.p95, 19);
    EXPECT_EQ(d.max, 20);
}

TEST(PerfFresh, RejectsFewerThanTwentySamples)
{
    perf::FreshSpec spec;
    spec.name = "short";
    spec.samples = 19;
    spec.command = [](int) { return perf::FreshCommand{"unused", {}, {}}; };
    EXPECT_THROW(perf::runFresh(spec), std::invalid_argument);
}

#ifndef _WIN32
TEST(PerfFresh, CountsFailedExitsAndMissingEventsWithoutNumbers)
{
    const std::string folder = testing::TempDir() + "/perf-fresh";
    perf::FreshSpec spec;
    spec.name = "fails";
    spec.traceFolder = folder;
    spec.spans = {{perf::kSpawnEvent, "never"}};
    spec.primingRuns = 1;
    int commands = 0;
    spec.command = [&](int sample) {
        ++commands;
        return perf::FreshCommand{"/bin/sh", {"-c", sample % 2 ? "exit 3" : "exit 0"}, {}};
    };
    const auto result = perf::runFresh(spec);
    EXPECT_EQ(commands, 21);
    EXPECT_EQ(result.failures, 21u);
    ASSERT_EQ(result.spans.size(), 1u);
    EXPECT_EQ(result.spans[0].ms.samples, 0u);
}

TEST(PerfFresh, MeasuresFromSpawnToTheChildsEvent)
{
    const std::string folder = testing::TempDir() + "/perf-fresh-ok";
    perf::FreshSpec spec;
    spec.name = "ok";
    spec.traceFolder = folder;
    spec.spans = {{perf::kSpawnEvent, "done"}};
    spec.memoryEvent = "done";
    spec.command = [](int) {
        return perf::FreshCommand{
            "/bin/sh",
            {"-c", "read spawn t < \"$HIKARISUB_PERF_TRACE\"; echo \"done $((t + 5000000))\" >> \"$HIKARISUB_PERF_TRACE\";"
                   " echo \"memory.done $((t + 6000000)) rss=1048576 peak=2097152 private=524288\" >> \"$HIKARISUB_PERF_TRACE\""},
            {}};
    };
    const auto result = perf::runFresh(spec);
    EXPECT_EQ(result.failures, 0u);
    ASSERT_EQ(result.spans.size(), 1u);
    EXPECT_EQ(result.spans[0].ms.samples, 20u);
    EXPECT_DOUBLE_EQ(result.spans[0].ms.p95, 5.0);
    EXPECT_DOUBLE_EQ(result.peakResidentMiB.p50, 2.0);
    EXPECT_DOUBLE_EQ(result.privateMiB.max, 0.5);
}
#endif
