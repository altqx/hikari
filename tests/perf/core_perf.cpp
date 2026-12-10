#include "heap_counter.h"
#include "perf_harness.h"

#include "hikari/application/edit_session.h"
#include "hikari/backends/process_metrics.h"
#include "hikari/core/ass_attachments.h"
#include "hikari/core/ass_load.h"
#include "hikari/core/ass_save.h"
#include "hikari/core/frame_timeline.h"

#include <algorithm>
#include <cstdio>
#include <cstring>
#if defined(__GLIBC__)
#include <malloc.h>
#endif
#include <initializer_list>
#include <iostream>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

using namespace hikari;

namespace {

constexpr std::size_t kCommitsBeforeNewHistory = 50;
constexpr std::size_t kCommitHeapPassOperations = 200;

template <typename Fn>
perf::BenchmarkResult runWithHeapPeak(const perf::PassOptions &pass, Fn &&fn)
{
    const auto mode = perf::heapCounterMode();
    const bool record = pass.heapPass && mode != perf::HeapCounterMode::Off;
    if (record)
        perf::resetHeapPeak();
    perf::BenchmarkResult result = fn();
    if (record) {
        result.heapPeakBytes = perf::heapPeakBytes();
        result.heapPeakScope = perf::heapPeakScopeName(mode);
    }
    return result;
}

struct ScriptShape {
    bool tlMode = false;
    std::size_t fontBytes = 0;
};

std::vector<std::byte> generateScript(int lines, ScriptShape shape = {})
{
    std::string s = "[Script Info]\nScriptType: v4.00+\n";
    if (shape.tlMode)
        s += "TLMode: Yes\nTLMode Style: TLMode Original\n";
    s += "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    char buf[256];
    for (int i = 0; i < lines; ++i) {
        const int ms = i * 1000;
        const int start[] = {ms / 3600000, ms / 60000 % 60, ms / 1000 % 60};
        const int end[] = {(ms + 900) / 3600000, (ms + 900) / 60000 % 60, (ms + 900) / 1000 % 60};
        if (shape.tlMode) {
            std::snprintf(buf, sizeof buf,
                          "Comment: 0,%d:%02d:%02d.00,%d:%02d:%02d.90,TLMode Original,,0,0,0,,Original %d\n", start[0],
                          start[1], start[2], end[0], end[1], end[2], i);
            s += buf;
        }
        std::snprintf(buf, sizeof buf,
                      "Dialogue: 0,%d:%02d:%02d.00,%d:%02d:%02d.90,Default,,0,0,0,,{\\i1}Line %d{\\i0} with some "
                      "text\n",
                      start[0], start[1], start[2], end[0], end[1], end[2], i);
        s += buf;
    }
    if (shape.fontBytes > 0) {
        std::vector<std::byte> font(shape.fontBytes);
        for (std::size_t i = 0; i < font.size(); ++i)
            font[i] = static_cast<std::byte>(i * 2654435761u >> 24);
        s += "\n[Fonts]\nfontname: generated_0.ttf\n";
        for (const std::u8string &line : core::encodeAssAttachment(font))
            (s += std::string(line.begin(), line.end())) += '\n';
    }
    std::vector<std::byte> out(s.size());
    std::memcpy(out.data(), s.data(), s.size());
    return out;
}

// Resident memory misses growth that reuses pages freed by earlier workloads; the allocator's bytes in use don't.
double heapMiB()
{
#if defined(__GLIBC__)
    const auto info = mallinfo2();
    return static_cast<double>(info.uordblks + info.hblkhd) / 1048576.0;
#else
    return -1;
#endif
}

class Commits {
public:
    explicit Commits(const core::Document &document) : m_document(document)
    {
        for (const auto *line : document.lines())
            m_spread.push_back(line->id);
    }

    void commitOne(application::EditSession &session)
    {
        const core::LineId line = m_spread[m_edits * 7'919 % m_spread.size()];
        const std::string number = std::to_string(m_edits++);
        const std::u8string text = u8"Edit " + std::u8string(number.begin(), number.end());
        if (!session.editDraftText(line, text) || !session.commitDraft())
            std::abort();
    }

    perf::BenchmarkResult timeCommits(std::string name, std::size_t commitsPerSession, const perf::PassOptions &pass,
                                      std::size_t heapPassOperations = perf::kHeapPassOperations)
    {
        std::optional<application::EditSession> session;
        std::size_t sinceReset = commitsPerSession;
        return perf::run({std::move(name), 5, 200, perf::kWarmWarmup,
                          [&] {
                              commitOne(*session);
                              ++sinceReset;
                          },
                          [&] {
                              if (sinceReset >= commitsPerSession) {
                                  session.emplace(m_document);
                                  sinceReset = 0;
                              }
                          },
                          heapPassOperations},
                         pass);
    }

    perf::BenchmarkResult residentHistory(std::string name, std::size_t commits)
    {
        const auto residentMiB = [] {
            return static_cast<double>(backends::processMemory(backends::currentProcessId()).residentBytes) / 1048576.0;
        };
        perf::BenchmarkResult history{std::move(name), std::chrono::milliseconds(0), {}, 0, {}};
        const double before = residentMiB();
        const double heapBefore = heapMiB();
        std::optional<application::EditSession> session(std::in_place, m_document);
        for (std::size_t step = 1; step <= commits; ++step) {
            commitOne(*session);
            if (step == 20 || step == 100 || step == commits) {
                const std::string after = "After" + std::to_string(step) + "Commits";
                history.observations["residentMiB" + after] = residentMiB() - before;
                if (heapBefore >= 0)
                    history.observations["heapMiB" + after] = heapMiB() - heapBefore;
            }
        }
        return history;
    }

private:
    const core::Document &m_document;
    std::vector<core::LineId> m_spread;
    std::size_t m_edits = 0;
};

}

int main(int argc, char **argv)
{
    std::vector<std::string> args(argv + 1, argv + argc);
    const auto pass = perf::takePassOptions(args);
    std::size_t historyCommits = 100;
    std::size_t fontHistoryCommits = 20;
    bool usable = pass && args.size() >= 2 && args.size() % 2 == 0;
    for (std::size_t i = 2; usable && i + 1 < args.size(); i += 2) {
        if (args[i] == "--history-commits")
            historyCommits = std::stoul(args[i + 1]);
        else if (args[i] == "--font-history-commits")
            fontHistoryCommits = std::stoul(args[i + 1]);
        else
            usable = false;
    }
    if (!usable) {
        std::cerr << "usage: hikari_core_perf <report.json> <reference-hosts.json> [--history-commits N]"
                     " [--font-history-commits N] [--heap-pass] [--only WORKLOAD]\n";
        return 2;
    }
    if (pass->heapPass)
        perf::startHeapCounting();
    const auto wants = [&](std::initializer_list<std::string_view> workloads) {
        return std::ranges::any_of(workloads, [&](std::string_view w) { return pass->wants(w); });
    };
    std::vector<perf::BenchmarkResult> results;
    std::optional<std::vector<std::byte>> script;
    if (wants({"core.ass_load.50k_lines", "core.edit_session.commit.50k", "core.ass_save.50k_lines",
               "core.edit_session.history.50k"}))
        script = generateScript(50'000);

    if (wants({"core.ass_load.50k_lines"}))
        results.push_back(runWithHeapPeak(*pass, [&] {
            return perf::run({"core.ass_load.50k_lines", 5, 200, perf::kWarmWarmup,
                              [&] {
                                  const auto r = core::loadAss(*script);
                                  if (r.document.lines().size() != 50'000)
                                      std::abort();
                              }},
                             *pass);
        }));

    std::optional<core::Document> document;
    std::optional<Commits> commits;
    const std::size_t scriptSize = script ? script->size() : 0;
    if (wants({"core.edit_session.commit.50k", "core.ass_save.50k_lines", "core.edit_session.history.50k"})) {
        document = core::loadAss(*script).document;
        script.reset();
        if (wants({"core.edit_session.commit.50k", "core.edit_session.history.50k"}))
            commits.emplace(*document);
    }
    if (wants({"core.edit_session.commit.50k"}))
        results.push_back(runWithHeapPeak(*pass, [&] {
            return commits->timeCommits("core.edit_session.commit.50k", kCommitsBeforeNewHistory, *pass,
                                        kCommitHeapPassOperations);
        }));

    if (wants({"core.ass_save.50k_lines"}))
        results.push_back(runWithHeapPeak(*pass, [&] {
            return perf::run({"core.ass_save.50k_lines", 5, 200, perf::kWarmWarmup,
                              [&] {
                                  if (core::encodeAss(*document).size() != scriptSize)
                                      std::abort();
                              }},
                             *pass);
        }));
    if (wants({"core.ass_save.renderer.tlmode.50k_lines"})) {
        const core::Document tlMode = core::loadAss(generateScript(50'000, {.tlMode = true})).document;
        results.push_back(runWithHeapPeak(*pass, [&] {
            return perf::run({"core.ass_save.renderer.tlmode.50k_lines", 5, 200, perf::kWarmWarmup,
                              [&] {
                                  if (core::encodeAss(tlMode, {.renderer = true}).empty())
                                      std::abort();
                              }},
                             *pass);
        }));
    }

    if (wants({"core.frame_lookup.ntsc.x1000"})) {
        const auto timeline =
            core::FrameTimeline::constantRate(*core::FrameRate::make(24000, 1001), core::DocumentTime(0));
        std::int64_t t = 0;
        // One lookup is near the clock's resolution: time batches of 1,000.
        results.push_back(runWithHeapPeak(*pass, [&] {
            return perf::run({"core.frame_lookup.ntsc.x1000", 5, 200, perf::kWarmWarmup,
                              [&] {
                                  for (int i = 0; i < 1'000; ++i) {
                                      t = (t + 41'711) % 3'600'000'000;
                                      if (!timeline.frameAtOrAfter(core::DocumentTime(t)))
                                          std::abort();
                                  }
                              }},
                             *pass);
        }));
    }

    if (wants({"core.edit_session.history.50k"}))
        results.push_back(
            runWithHeapPeak(*pass, [&] { return commits->residentHistory("core.edit_session.history.50k", historyCommits); }));
    if (wants({"core.edit_session.commit.50k_fonts", "core.edit_session.history.50k_fonts"})) {
        const core::Document withFonts =
            core::loadAss(generateScript(50'000, {.fontBytes = 5 * 1024 * 1024})).document;
        Commits fontCommits(withFonts);
        if (wants({"core.edit_session.commit.50k_fonts"}))
            results.push_back(runWithHeapPeak(
                *pass, [&] { return fontCommits.timeCommits("core.edit_session.commit.50k_fonts", 10, *pass); }));
        if (wants({"core.edit_session.history.50k_fonts"}))
            results.push_back(runWithHeapPeak(*pass, [&] {
                return fontCommits.residentHistory("core.edit_session.history.50k_fonts", fontHistoryCommits);
            }));
    }
    if (pass->heapPass)
        perf::stopHeapCounting();
    if (results.empty()) {
        std::cerr << "hikari_core_perf: no workload named " << pass->only << "\n";
        return 2;
    }

    const auto host = perf::currentHost();
    const bool calibrated = perf::isCalibrated(host, args[1]);
    if (!perf::writeReport(args[0], host, calibrated, results))
        return 1;
    for (const auto &r : results) {
        std::cout << r.name << ": p95 per run (us):";
        for (const auto &s : r.runs)
            std::cout << ' ' << s.p95Us;
        std::cout << "  spread " << r.p95SpreadPercent << "%";
        for (const auto &[key, value] : r.observations)
            std::cout << "  " << key << " " << value;
        if (r.heapPeakBytes) {
            std::cout << "  heapPeakBytes " << *r.heapPeakBytes;
            if (r.heapPeakScope == "cpp-only")
                std::cout << " (cpp-only)";
        }
        std::cout << "\n";
    }
    std::cout << (calibrated ? "calibrated host\n" : "uncalibrated host: observations only\n");
    return 0;
}
