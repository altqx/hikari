#include "perf_harness.h"

#include "hikari/backends/helper_protocol.h"
#include "hikari/backends/process_metrics.h"

#include <algorithm>
#include <cstdlib>
#include <iostream>
#include <string>
#include <vector>

using namespace hikari;
using backends::helper::Decoder;
using backends::helper::Frame;
using backends::helper::Kind;

namespace {

constexpr std::size_t kRead = 64 * 1024;

double residentMiB()
{
    return static_cast<double>(backends::processMemory(backends::currentProcessId()).residentBytes) / 1048576.0;
}

Frame bgraFrame(int width, int height)
{
    Frame f{Kind::Terminal, 0, 1, 2, 3, {}};
    f.payload.resize(static_cast<std::size_t>(width) * height * 4);
    for (std::size_t i = 0; i < f.payload.size(); ++i)
        f.payload[i] = static_cast<std::byte>(i * 31);
    return f;
}

// What the host does with one frame: encode on the helper side, then pipe-sized reads into the decoder.
void transfer(const Frame &frame)
{
    const auto bytes = backends::helper::encode(frame);
    Decoder decoder;
    std::size_t taken = 0;
    for (std::size_t done = 0; done < bytes.size(); done += kRead) {
        decoder.feed(bytes.data() + done, std::min(kRead, bytes.size() - done));
        while (auto f = decoder.next())
            taken += f->payload.size();
    }
    if (taken != frame.payload.size())
        std::abort();
}

// A frame batch whose reads all end mid-frame: the decoder's buffer is what grows.
perf::BenchmarkResult batchBuffer()
{
    constexpr int kFrames = 500;
    const auto one = backends::helper::encode(bgraFrame(128, 128));
    std::vector<std::byte> stream;
    for (int i = 0; i < kFrames; ++i)
        stream.insert(stream.end(), one.begin(), one.end());
    const std::size_t read = one.size() * 3 / 4;
    perf::BenchmarkResult result{"backends.helper_framing.batch_500_mid_frame", std::chrono::milliseconds(0), {}, 0, {}};
    const double before = residentMiB();
    double peak = 0;
    {
        Decoder decoder;
        int taken = 0;
        for (std::size_t done = 0; done < stream.size(); done += read) {
            decoder.feed(stream.data() + done, std::min(read, stream.size() - done));
            while (decoder.next())
                ++taken;
            peak = std::max(peak, residentMiB() - before);
        }
        if (taken != kFrames)
            std::abort();
    }
    result.observations["streamMiB"] = static_cast<double>(stream.size()) / 1048576.0;
    result.observations["peakResidentMiBOverStart"] = peak;
    return result;
}

}

int main(int argc, char **argv)
{
    if (argc != 3) {
        std::cerr << "usage: hikari_video_perf <report.json> <reference-hosts.json>\n";
        return 2;
    }
    std::vector<perf::BenchmarkResult> results;

    const auto frame1080 = bgraFrame(1920, 1080);
    results.push_back(perf::run({"backends.helper_framing.frame_1080p_bgra", 5, 200, perf::kWarmWarmup,
                                 [&] { transfer(frame1080); }}));
    results.push_back(batchBuffer());

    const auto host = perf::currentHost();
    const bool calibrated = perf::isCalibrated(host, argv[2]);
    if (!perf::writeReport(argv[1], host, calibrated, results))
        return 1;
    for (const auto &r : results) {
        std::cout << r.name << ": p95 per run (us):";
        for (const auto &s : r.runs)
            std::cout << ' ' << s.p95Us;
        std::cout << "  spread " << r.p95SpreadPercent << "%";
        for (const auto &[key, value] : r.observations)
            std::cout << "  " << key << " " << value;
        std::cout << "\n";
    }
    std::cout << (calibrated ? "calibrated host\n" : "uncalibrated host: observations only\n");
    return 0;
}
