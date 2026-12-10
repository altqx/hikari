#include "perf_harness.h"

#include "hikari/application/document_overlay.h"
#include "hikari/core/ass_load.h"
#include "hikari/core/ass_save.h"

#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <initializer_list>
#include <iostream>
#include <string>
#include <string_view>
#include <vector>

using namespace hikari;

namespace {

core::Document makeDocument(int lines)
{
    std::string s = "[Script Info]\n"
                    "ScriptType: v4.00+\n"
                    "PlayResX: 1920\n"
                    "PlayResY: 1080\n"
                    "ScaledBorderAndShadow: yes\n\n"
                    "[V4+ Styles]\n"
                    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, "
                    "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, "
                    "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
                    "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,"
                    "10,10,10,1\n\n"
                    "[Events]\n"
                    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    s.reserve(static_cast<std::size_t>(lines) * 96);
    char buf[256];
    for (int i = 0; i < lines; ++i) {
        const int ms = i * 1000;
        std::snprintf(buf, sizeof buf,
                      "Dialogue: 0,%d:%02d:%02d.00,%d:%02d:%02d.90,Default,,0,0,0,,{\\pos(100,200)}Line %d text\n",
                      ms / 3600000, ms / 60000 % 60, ms / 1000 % 60, (ms + 900) / 3600000, (ms + 900) / 60000 % 60,
                      (ms + 900) / 1000 % 60, i);
        s += buf;
    }
    std::vector<std::byte> bytes(s.size());
    std::memcpy(bytes.data(), s.data(), s.size());
    return core::loadAss(bytes).document;
}

}

int main(int argc, char **argv)
{
    std::vector<std::string> args(argv + 1, argv + argc);
    const auto pass = perf::takePassOptions(args);
    if (!pass || args.size() != 2) {
        std::cerr << "usage: hikari_overlay_perf <report.json> <reference-hosts.json> [--heap-pass] [--only WORKLOAD]\n";
        return 2;
    }
    const auto wants = [&](std::initializer_list<std::string_view> workloads) {
        return std::ranges::any_of(workloads, [&](std::string_view w) { return pass->wants(w); });
    };

    const core::Document doc = makeDocument(50'000);
    std::vector<core::LineId> targets;
    targets.reserve(100);
    for (int i = 0; i < 100; ++i)
        targets.push_back(core::LineId{static_cast<std::uint64_t>(1 + i * 499)});
    if (!doc.line(targets.back()))
        std::abort();

    std::vector<perf::BenchmarkResult> results;

    if (wants({"api.overlay.only_line.50k"})) {
        std::size_t cursor = 0;
        results.push_back(perf::run({"api.overlay.only_line.50k", 5, 200, perf::kWarmWarmup,
                                     [&] {
                                         const core::LineId id = targets[cursor++ % targets.size()];
                                         const core::Document only = application::withOnlyLine(doc, id);
                                         const auto encoded = core::encodeAss(only, core::AssSaveOptions{.renderer = true});
                                         if (encoded.empty())
                                             std::abort();
                                     }},
                                    *pass));
    }

    if (wants({"api.overlay.typeset_check.50k"})) {
        std::size_t cursor = 0;
        const std::u8string replacement = u8"{\\pos(120,240)}Placed sign";
        results.push_back(perf::run({"api.overlay.typeset_check.50k", 5, 200, perf::kWarmWarmup,
                                     [&] {
                                         const core::LineId id = targets[cursor++ % targets.size()];
                                         core::Document drawn = application::withOnlyLine(doc, id);
                                         if (!drawn.editLine(id, [&](core::LineRecord &r) {
                                                 r.text = replacement;
                                                 r.unparsed = false;
                                             }))
                                             std::abort();
                                         if (core::encodeAss(drawn, core::AssSaveOptions{.renderer = true}).empty())
                                             std::abort();
                                     }},
                                    *pass));
    }

    if (results.empty()) {
        std::cerr << "hikari_overlay_perf: no workload named " << pass->only << "\n";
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
        std::cout << "  spread " << r.p95SpreadPercent << "%\n";
    }
    return 0;
}
