#include "fresh_run.h"
#include "perf_harness.h"

#include <gtest/gtest.h>

#include <stdexcept>
#include <string>
#include <vector>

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
    EXPECT_THROW(perf::run({"short", 5, 199, perf::kWarmWarmup, [&] { ++calls; }}, perf::PassOptions{}),
                 std::invalid_argument);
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
