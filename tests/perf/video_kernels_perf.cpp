#include "perf_harness.h"

#include "hikari/application/subtitle_render.h"
#include "hikari/backends/overlay_blend.h"
#include "hikari/backends/video_frame_bgra.h"

#include <QCoreApplication>
#include <QVideoFrame>
#include <QVideoFrameFormat>

#include <cstdlib>
#include <cstring>
#include <iostream>
#include <random>
#include <string>
#include <vector>

using namespace hikari;

namespace {

// A 10-bit 4K frame with noise in every sample, as a hardware decoder hands it over.
QVideoFrame p010Frame(int width, int height)
{
    QVideoFrameFormat format(QSize(width, height), QVideoFrameFormat::Format_P010);
    format.setColorSpace(QVideoFrameFormat::ColorSpace_BT709);
    QVideoFrame frame(format);
    if (!frame.map(QVideoFrame::WriteOnly))
        std::abort();
    std::mt19937 random(1682);
    for (int plane = 0; plane < frame.planeCount(); ++plane) {
        auto *samples = reinterpret_cast<std::uint16_t *>(frame.bits(plane));
        const auto count = static_cast<std::size_t>(frame.mappedBytes(plane)) / 2;
        for (std::size_t i = 0; i < count; ++i)
            samples[i] = static_cast<std::uint16_t>((random() & 0x3ff) << 6);
    }
    frame.unmap();
    return frame;
}

// Straight-alpha BGRA as VSFilter draws it: `cover` of the rows carry signs, the rest is clear.
std::vector<std::uint8_t> straightOverlay(int width, int height, double cover)
{
    std::vector<std::uint8_t> out(static_cast<std::size_t>(width) * height * 4, 0);
    std::mt19937 random(1682);
    for (int y = 0; y < height; ++y) {
        if ((y * 7919 % height) >= cover * height)
            continue;
        for (int x = width / 8; x < width - width / 8; ++x) {
            std::uint8_t *p = out.data() + (static_cast<std::size_t>(y) * width + x) * 4;
            p[0] = static_cast<std::uint8_t>(random());
            p[1] = static_cast<std::uint8_t>(random());
            p[2] = static_cast<std::uint8_t>(random());
            p[3] = static_cast<std::uint8_t>(x % 3 == 0 ? 255 : random());
        }
    }
    return out;
}

}

int main(int argc, char **argv)
{
    QCoreApplication app(argc, argv);
    if (argc != 3) {
        std::cerr << "usage: hikari_video_kernels_perf <report.json> <reference-hosts.json>\n";
        return 2;
    }
    std::vector<perf::BenchmarkResult> results;

    const QVideoFrame p010 = p010Frame(3840, 2160);
    application::IndexedFrame planes, bgra;
    results.push_back(perf::run({"backends.video.p010_4k_to_planes", 5, 200, perf::kWarmWarmup, [&] {
                                     if (!backends::videoFrameToYcbcr(p010, planes))
                                         std::abort();
                                 }}));
    results.push_back(perf::run({"backends.video.p010_4k_to_bgra", 5, 200, perf::kWarmWarmup, [&] {
                                     if (!backends::videoFrameToBgra(p010, bgra))
                                         std::abort();
                                 }}));

    constexpr int kWidth = 1920, kHeight = 1080;
    for (const auto &[name, cover] : {std::pair{"sparse", 0.15}, std::pair{"dense", 0.9}}) {
        const auto source = straightOverlay(kWidth, kHeight, cover);
        std::vector<std::uint8_t> pixels(source.size());
        const auto premultiply = [&] {
            backends::premultiplyStraightAlpha(pixels.data(), kWidth, kHeight, kWidth * 4);
        };
        const auto restore = [&] { std::memcpy(pixels.data(), source.data(), source.size()); };
        results.push_back(perf::run({std::string("backends.overlay.premultiply_1080p_") + name, 5, 200,
                                     perf::kWarmWarmup, premultiply, restore}));
    }

    auto premultiplied = straightOverlay(kWidth, kHeight, 0.3);
    backends::premultiplyStraightAlpha(premultiplied.data(), kWidth, kHeight, kWidth * 4);
    application::OverlayFrame overlay;
    overlay.width = kWidth;
    overlay.height = kHeight;
    overlay.stride = kWidth * 4;
    overlay.pixels = application::OverlayPixels(std::move(premultiplied));
    overlay.empty = false;
    const std::vector<std::uint8_t> picture(static_cast<std::size_t>(kWidth) * kHeight * 4, 0x80);
    std::vector<std::uint8_t> composited(picture.size());
    const auto composite = [&] {
        application::compositeOverlay(overlay, composited.data(), kWidth, kHeight, kWidth * 4);
    };
    const auto restore = [&] { std::memcpy(composited.data(), picture.data(), picture.size()); };
    results.push_back(
        perf::run({"application.overlay.composite_1080p", 5, 200, perf::kWarmWarmup, composite, restore}));

    const auto host = perf::currentHost();
    const bool calibrated = perf::isCalibrated(host, argv[2]);
    if (!perf::writeReport(argv[1], host, calibrated, results))
        return 1;
    for (const auto &r : results) {
        std::cout << r.name << ": p50/p95 per run (us):";
        for (const auto &s : r.runs)
            std::cout << ' ' << s.p50Us << '/' << s.p95Us;
        std::cout << "  spread " << r.p95SpreadPercent << "%\n";
    }
    std::cout << (calibrated ? "calibrated host\n" : "uncalibrated host: observations only\n");
    return 0;
}
