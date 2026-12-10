#include "perf_harness.h"

#include "../application/legacy_keyframe_files.h"
#include "hikari/application/keyframe_files.h"
#include "hikari/backends/process_metrics.h"

#include <QByteArray>
#include <QFile>
#include <QTemporaryDir>

#include <algorithm>
#include <cstdlib>
#include <iostream>
#include <string>
#include <string_view>
#include <vector>

using namespace hikari;

namespace {

constexpr std::size_t kStatsBytes = 50u * 1024 * 1024;

double residentMiB()
{
    return static_cast<double>(backends::processMemory(backends::currentProcessId()).residentBytes) / 1048576.0;
}

std::string x264Stats()
{
    std::string text = "#options: 1920x1080 fps=24000/1001 keyint=250 min-keyint=23\n";
    for (int frame = 0; text.size() < kStatsBytes; ++frame) {
        const char type = frame % 250 == 0 ? 'I' : frame % 3 == 0 ? 'P' : 'b';
        text += "in:" + std::to_string(frame) + " out:" + std::to_string(frame) + " type:" + type +
                " dur:2 cpbdur:2 q:23.00 aq:22.00 tex:123456 mv:7890 misc:1234 imb:56 pmb:78 smb:90 d:- ref:0 ;\n";
    }
    return text;
}

std::vector<int> readAndParse(const QString &path, std::vector<int> (*parse)(std::string_view))
{
    QFile f(path);
    if (!f.open(QIODevice::ReadOnly))
        std::abort();
    const QByteArray bytes = f.readAll();
    return parse(std::string_view(bytes.constData(), static_cast<std::size_t>(bytes.size())));
}

perf::BenchmarkResult guiBlocked(const char *name, const QString &path, std::vector<int> (*parse)(std::string_view))
{
    const double before = residentMiB();
    double peak = 0;
    auto result = perf::run({name, 5, 200, perf::kWarmWarmup, [&] {
                                 const auto frames = readAndParse(path, parse);
                                 if (frames.empty())
                                     std::abort();
                                 peak = std::max(peak, residentMiB() - before);
                             }});
    result.observations["fileMiB"] = static_cast<double>(QFile(path).size()) / 1048576.0;
    result.observations["peakResidentMiBOverStart"] = peak;
    return result;
}

}

int main(int argc, char **argv)
{
    if (argc != 3) {
        std::cerr << "usage: hikari_keyframes_perf <report.json> <reference-hosts.json>\n";
        return 2;
    }
    QTemporaryDir dir;
    const QString path = dir.filePath(QStringLiteral("x264_2pass.log.stats"));
    {
        QFile out(path);
        const std::string text = x264Stats();
        if (!dir.isValid() || !out.open(QIODevice::WriteOnly) ||
            out.write(text.data(), static_cast<qint64>(text.size())) != static_cast<qint64>(text.size()))
            return 1;
    }
    if (readAndParse(path, &application::parseKeyframes) != readAndParse(path, &legacy::parseKeyframes))
        return 1;

    std::vector<perf::BenchmarkResult> results;
    results.push_back(guiBlocked("application.keyframes.open_50mib_x264_stats", path, &application::parseKeyframes));
    results.push_back(
        guiBlocked("application.keyframes.open_50mib_x264_stats_legacy_cpp", path, &legacy::parseKeyframes));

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
