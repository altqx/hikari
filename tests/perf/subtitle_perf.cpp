#include "heavy_script.h"
#include "perf_harness.h"

#include "hikari/backends/libass_renderer.h"

#include <cstdlib>
#include <iostream>
#include <string>
#include <vector>

using namespace hikari;
using perf::heavyScript;
using perf::testFont;

int main(int argc, char **argv)
{
    if (argc < 3) {
        std::cerr << "usage: hikari_subtitle_perf <report.json> <reference-hosts.json>\n";
        return 2;
    }
    backends::LibassRenderer renderer;
    if (!renderer.prepare({heavyScript(), {{"Titillium Web", testFont()}}, "Titillium Web", false}))
        return 1;
    std::vector<perf::BenchmarkResult> results;
    struct Size {
        const char *name;
        int width, height, videoWidth, videoHeight;
    };
    for (const Size size : {Size{"video_1080p", 1920, 1080, 1920, 1080}, Size{"screen_1080p.video_720p", 1920, 1080, 1280, 720},
                            Size{"screen_4k.video_1080p", 3840, 2160, 1920, 1080}}) {
        std::int64_t us = 0;
        results.push_back(perf::run({std::string("subtitles.heavy.") + size.name, 5, 200, perf::kWarmWarmup, [&] {
            us = (us + 41'708) % 60'000'000;
            const auto frame = renderer.renderScaled(core::DocumentTime(us), size.width, size.height, size.videoWidth,
                                                     size.videoHeight);
            if (!frame || frame->empty)
                std::abort();
        }}));
    }

    const auto host = perf::currentHost();
    const bool calibrated = perf::isCalibrated(host, argv[2]);
    if (!perf::writeReport(argv[1], host, calibrated, results))
        return 1;
    for (const auto &r : results) {
        std::cout << r.name << ": p50/p95/max per run (ms):";
        for (const auto &s : r.runs)
            std::cout << ' ' << s.p50Us / 1000 << '/' << s.p95Us / 1000 << '/' << s.maxUs / 1000;
        std::cout << "  spread " << r.p95SpreadPercent << "%\n";
    }
    std::cout << (calibrated ? "calibrated host\n" : "uncalibrated host: observations only\n");
    return 0;
}
