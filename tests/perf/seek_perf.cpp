#include "heavy_script.h"
#include "perf_harness.h"

#include "hikari/application/presenter.h"
#include "hikari/application/video_session.h"
#include "hikari/backends/ffms_indexed_source.h"
#include "hikari/backends/libass_renderer.h"

#include <QCoreApplication>
#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QTimer>

#include <algorithm>
#include <functional>
#include <cstdlib>
#include <iostream>
#include <sstream>
#include <optional>
#include <random>
#include <string>
#include <vector>

using namespace hikari;
using application::VideoSession;

namespace {

struct Presenter : application::PresenterPort {
    int shown = -1;
    void present(application::Presentation p, Done done) override
    {
        shown = p.frame ? p.frame->index : -1;
        done({p.generation, application::PresentOutcome::Accepted, application::PresentStage::Rendered, {}});
    }
};

double helperPeakResidentMiB()
{
    const QByteArray parent = "\nPPid:\t" + QByteArray::number(QCoreApplication::applicationPid()) + "\n";
    for (const QString &pid : QDir(QStringLiteral("/proc")).entryList(QDir::Dirs | QDir::NoDotAndDotDot)) {
        QFile file(QStringLiteral("/proc/%1/status").arg(pid));
        if (!file.open(QIODevice::ReadOnly))
            continue;
        const QByteArray status = file.readAll();
        const qsizetype at = status.indexOf("\nVmHWM:");
        if (!status.startsWith("Name:\thikari-media-h") || !status.contains(parent) || at < 0)
            continue;
        return status.mid(at + 7, status.indexOf('\n', at + 1) - at - 7).trimmed().split(' ').front().toDouble() / 1024.0;
    }
    return -1;
}

bool waitFor(const std::function<bool()> &done, int ms = 60'000)
{
    QElapsedTimer t;
    t.start();
    while (!done() && t.elapsed() < ms)
        QCoreApplication::processEvents(QEventLoop::WaitForMoreEvents, 5);
    return done();
}

perf::BenchmarkResult measure(const std::string &fixture, int decoderThreads)
{
    backends::FfmsIndexedSource source{QStringLiteral(HIKARI_MEDIA_HELPER)};
    source.setDecodeThreads({decoderThreads, decoderThreads});
    backends::LibassRenderer renderer;
    VideoSession video{source, renderer};
    Presenter presenter;
    video.setPresenter(&presenter);
    video.setFrameWorker([](std::function<void()> task) {
        QMetaObject::invokeMethod(QCoreApplication::instance(), std::move(task), Qt::QueuedConnection);
    });
    video.setFonts({{"Titillium Web", perf::testFont()}});
    video.setSubtitles(perf::heavyScript());
    video.open(fixture);
    if (!waitFor([&] { return video.state() == VideoSession::State::Ready && presenter.shown == 0; }))
        std::abort();

    QElapsedTimer clock;
    clock.start();
    qint64 lastTick = clock.nsecsElapsed(), worstGapNs = 0;
    QTimer ticker;
    ticker.setTimerType(Qt::PreciseTimer);
    ticker.setInterval(1);
    QObject::connect(&ticker, &QTimer::timeout, [&] {
        const qint64 now = clock.nsecsElapsed();
        worstGapNs = std::max(worstGapNs, now - lastTick);
        lastTick = now;
    });
    ticker.start();

    std::mt19937 random(1682);
    std::uniform_int_distribution<int> pick(0, video.frameCount() - 1);
    std::vector<double> worstGapsMs;
    const auto seek = [&] {
        const int target = pick(random);
        presenter.shown = -1;
        lastTick = clock.nsecsElapsed();
        worstGapNs = 0;
        video.seekTo(*video.frameStart(target));
        if (!waitFor([&] { return presenter.shown == target; }))
            std::abort();
        worstGapsMs.push_back(static_cast<double>(worstGapNs) / 1e6);
    };
    const std::string name = "application.video.paused_seek_1080p";
    const std::string named = decoderThreads == 1 ? name : name + ".threads_" + std::to_string(decoderThreads);
    auto result = perf::run({named, 5, 200, perf::kWarmWarmup, seek});
    worstGapsMs.erase(worstGapsMs.begin(), worstGapsMs.end() - 5 * 200);
    std::ranges::sort(worstGapsMs);
    result.observations["guiBusyMsP95"] = perf::nearestRank(worstGapsMs, 95);
    result.observations["guiBusyMsP99"] = perf::nearestRank(worstGapsMs, 99);
    result.observations["guiBusyMsMax"] = worstGapsMs.back();

    std::vector<double> batchMs;
    for (int i = 0; i < 4; ++i) {
        std::optional<std::expected<application::IndexedSourcePort::ShrunkFrames, application::SourceError>> batch;
        QElapsedTimer t;
        t.start();
        source.shrunkFrames(0, video.frameCount() - 1, 10, 160, false, [&](auto r) { batch = std::move(r); });
        if (!waitFor([&] { return batch.has_value(); }) || !*batch)
            std::abort();
        if (i > 0)
            batchMs.push_back(static_cast<double>(t.nsecsElapsed()) / 1e6);
    }
    std::ranges::sort(batchMs);
    result.observations["batchEvery10thMsMedian"] = batchMs[batchMs.size() / 2];
    result.observations["helperPeakResidentMiB"] = helperPeakResidentMiB();
    return result;
}

}

int main(int argc, char **argv)
{
    QCoreApplication app(argc, argv);
    if (argc != 4 && argc != 5) {
        std::cerr << "usage: hikari_seek_perf <report.json> <reference-hosts.json> <1080p-fixture.mkv> [threads,...]\n";
        return 2;
    }
    std::vector<int> threads;
    std::istringstream list(argc == 5 ? argv[4] : "1");
    for (std::string item; std::getline(list, item, ',');)
        threads.push_back(std::stoi(item));
    std::vector<perf::BenchmarkResult> results;
    for (const int n : threads)
        results.push_back(measure(argv[3], n));

    const auto host = perf::currentHost();
    const bool calibrated = perf::isCalibrated(host, argv[2]);
    if (!perf::writeReport(argv[1], host, calibrated, results))
        return 1;
    for (const auto &r : results) {
        std::cout << r.name << ": p95/p99 per run (us):";
        for (const auto &s : r.runs)
            std::cout << ' ' << s.p95Us << '/' << s.p99Us;
        std::cout << "  spread " << r.p95SpreadPercent << "%";
        for (const auto &[key, value] : r.observations)
            std::cout << "  " << key << " " << value;
        std::cout << "\n";
    }
    std::cout << (calibrated ? "calibrated host\n" : "uncalibrated host: observations only\n");
    return 0;
}
