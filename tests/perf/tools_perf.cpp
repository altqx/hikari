#include "perf_harness.h"

#include "hikari/application/edit_session.h"
#include "hikari/application/legacy_timebase.h"
#include "hikari/application/resample.h"
#include "hikari/application/shift_times.h"
#include "hikari/backends/process_metrics.h"
#include "hikari/core/ass_load.h"

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <iostream>
#include <string>
#include <vector>

#if defined(__GLIBC__)
#include <malloc.h>
#endif

using namespace hikari;
using namespace hikari::application;

namespace {

std::vector<std::byte> generateShiftScript(int lines)
{
    std::string s = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n"
                    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    s.reserve(static_cast<std::size_t>(lines) * 96);
    char buf[256];
    for (int i = 0; i < lines; ++i) {
        const int startMs = i * 2000 + 100;
        const int endMs = startMs + 1500;
        const char *style = (i % 4 == 0) ? "Sign" : "Default";
        std::snprintf(buf, sizeof buf,
                      "Dialogue: 0,%d:%02d:%02d.%02d,%d:%02d:%02d.%02d,%s,,0,0,0,,{\\i1}Line %d{\\i0} sample text\n",
                      startMs / 3600000, (startMs / 60000) % 60, (startMs / 1000) % 60, (startMs / 10) % 100,
                      endMs / 3600000, (endMs / 60000) % 60, (endMs / 1000) % 60, (endMs / 10) % 100, style, i);
        s += buf;
    }
    std::vector<std::byte> out(s.size());
    std::memcpy(out.data(), s.data(), s.size());
    return out;
}

std::vector<std::byte> generateResampleScript(int lines, bool tagged)
{
    std::string s =
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n"
        "[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, "
        "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, "
        "MarginR, MarginV, Encoding\n"
        "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,20,20,20,1\n\n"
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    s.reserve(static_cast<std::size_t>(lines) * 112);
    char buf[256];
    for (int i = 0; i < lines; ++i) {
        const int startMs = i * 1000;
        const int endMs = startMs + 900;
        if (tagged) {
            std::snprintf(buf, sizeof buf,
                          "Dialogue: 0,%d:%02d:%02d.%02d,%d:%02d:%02d.%02d,Default,,10,10,15,,{\\pos(%d,%d)\\fs36\\bord2.5}Line %d\n",
                          startMs / 3600000, (startMs / 60000) % 60, (startMs / 1000) % 60, (startMs / 10) % 100,
                          endMs / 3600000, (endMs / 60000) % 60, (endMs / 1000) % 60, (endMs / 10) % 100,
                          100 + (i % 800), 80 + (i % 500), i);
        } else {
            std::snprintf(buf, sizeof buf,
                          "Dialogue: 0,%d:%02d:%02d.%02d,%d:%02d:%02d.%02d,Default,,0,0,0,,Plain dialogue line %d\n",
                          startMs / 3600000, (startMs / 60000) % 60, (startMs / 1000) % 60, (startMs / 10) % 100,
                          endMs / 3600000, (endMs / 60000) % 60, (endMs / 1000) % 60, (endMs / 10) % 100, i);
        }
        s += buf;
    }
    std::vector<std::byte> out(s.size());
    std::memcpy(out.data(), s.data(), s.size());
    return out;
}

LegacyTimebase makeTimebase(int frames)
{
    std::vector<int> times;
    times.reserve(static_cast<std::size_t>(frames));
    for (int i = 0; i < frames; ++i)
        times.push_back(i * 40);
    return LegacyTimebase(std::move(times), 25.0);
}

double heapMiB()
{
#if defined(__GLIBC__)
    const auto info = mallinfo2();
    return static_cast<double>(info.uordblks + info.hblkhd) / 1048576.0;
#else
    return -1.0;
#endif
}

}

int main(int argc, char **argv)
{
    if (argc != 3) {
        std::cerr << "usage: hikari_tools_perf <report.json> <reference-hosts.json>\n";
        return 2;
    }

    constexpr int kLines = 50'000;
    constexpr int kKeyframes = 3'000;
    const auto bytes = generateShiftScript(kLines);
    EditSession session(core::loadAss(bytes).document);
    const auto firstId = session.document().lines().front()->id;
    session.setSelection(Selection{firstId, {firstId}, firstId, {}});
    const LegacyTimebase tb = makeTimebase(2'600'000);

    ShiftContext ctx;
    ctx.timebase = &tb;
    ctx.keyframes.reserve(kKeyframes);
    for (int i = 0; i < kKeyframes; ++i)
        ctx.keyframes.push_back(i * 800 + 50);

    ShiftTimesSettings snapSettings;
    snapSettings.postprocessor = 16 | 1 | 2 | 4 | 8;
    snapSettings.leadIn = 120;
    snapSettings.leadOut = 160;
    snapSettings.thresholdStart = 200;
    snapSettings.thresholdEnd = 300;
    snapSettings.keyframeBeforeStart = 200;
    snapSettings.keyframeAfterStart = 200;
    snapSettings.keyframeBeforeEnd = 200;
    snapSettings.keyframeAfterEnd = 200;

    ShiftTimesSettings styleSettings;
    styleSettings.timeMs = 500;
    styleSettings.whichLines = 5;
    styleSettings.styles = u8"Sign,Title,Caption";

    std::vector<perf::BenchmarkResult> results;
    {
        const double heapBefore = heapMiB();
        auto r = perf::run({"application.shift_times.plan_keyframe_snap_50k_3k", 5, 200, perf::kWarmWarmup, [&] {
            const auto plan = planShift(session, snapSettings, ctx);
            if (!plan || plan->lines.size() != kLines)
                std::abort();
        }});
        if (heapBefore >= 0)
            r.observations["heapDeltaMiB"] = heapMiB() - heapBefore;
        results.push_back(std::move(r));
    }
    {
        const double heapBefore = heapMiB();
        auto r = perf::run({"application.shift_times.plan_styles_50k", 5, 200, perf::kWarmWarmup, [&] {
            const auto plan = planShift(session, styleSettings, {});
            if (!plan || plan->lines.empty())
                std::abort();
        }});
        if (heapBefore >= 0)
            r.observations["heapDeltaMiB"] = heapMiB() - heapBefore;
        results.push_back(std::move(r));
    }
    {
        const core::Document base = core::loadAss(generateResampleScript(kLines, true)).document;
        core::Document doc;
        const double heapBefore = heapMiB();
        auto r = perf::run({"application.resample.resize_50k_tagged", 5, 200, perf::kWarmWarmup,
                            [&] { resizeSubtitles(doc, 1.5f, 1.5f, false); },
                            [&] { doc = base; }});
        if (heapBefore >= 0)
            r.observations["heapDeltaMiB"] = heapMiB() - heapBefore;
        results.push_back(std::move(r));
    }
    {
        const core::Document base = core::loadAss(generateResampleScript(kLines, false)).document;
        core::Document doc;
        const double heapBefore = heapMiB();
        auto r = perf::run({"application.resample.resize_50k_plain", 5, 200, perf::kWarmWarmup,
                            [&] { resizeSubtitles(doc, 1.5f, 1.5f, false); },
                            [&] { doc = base; }});
        if (heapBefore >= 0)
            r.observations["heapDeltaMiB"] = heapMiB() - heapBefore;
        results.push_back(std::move(r));
    }

    const auto host = perf::currentHost();
    const bool calibrated = perf::isCalibrated(host, argv[2]);
    if (!perf::writeReport(argv[1], host, calibrated, results))
        return 1;
    for (const auto &r : results) {
        std::cout << r.name << ": p50/p95 per run (us):";
        for (const auto &s : r.runs)
            std::cout << ' ' << s.p50Us << '/' << s.p95Us;
        std::cout << "  spread " << r.p95SpreadPercent << "%";
        for (const auto &[key, value] : r.observations)
            std::cout << "  " << key << " " << value;
        std::cout << "\n";
    }
    std::cout << (calibrated ? "calibrated host\n" : "uncalibrated host: observations only\n");
    return 0;
}
