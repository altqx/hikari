#include "heavy_script.h"
#include "perf_harness.h"

#include "hikari/application/presenter.h"
#include "hikari/application/video_session.h"
#include "hikari/backends/ffms_indexed_source.h"
#include "hikari/backends/libass_renderer.h"

#include <QCoreApplication>
#include <QElapsedTimer>
#include <QTimer>

#include <algorithm>
#include <cmath>
#include <cstdlib>
#include <fstream>
#include <functional>
#include <iostream>
#include <string>
#include <vector>

using namespace hikari;
using application::VideoSession;

namespace {

constexpr int kViewWidth = 1000, kViewHeight = 562;

struct Presenter : application::PresenterPort {
    int presented = 0;
    void present(application::Presentation p, Done done) override
    {
        ++presented;
        done({p.generation, application::PresentOutcome::Accepted, application::PresentStage::Rendered, {}});
    }
};

bool waitFor(const std::function<bool()> &done, int ms = 60'000)
{
    QElapsedTimer t;
    t.start();
    while (!done() && t.elapsed() < ms)
        QCoreApplication::processEvents(QEventLoop::WaitForMoreEvents, 5);
    return done();
}

// The whole picture's on-screen size, and the part of it the view shows.
void setView(VideoSession &video, int width, int height, application::PixelRect visible)
{
    video.setScreenSize(application::ScreenView{width, height, visible});
}

void viewAtZoom(VideoSession &video, double zoom)
{
    const int width = static_cast<int>(std::lround(kViewWidth * zoom));
    const int height = static_cast<int>(std::lround(kViewHeight * zoom));
    setView(video, width, height, {(width - kViewWidth) / 2, (height - kViewHeight) / 2, kViewWidth, kViewHeight});
}

#ifdef __linux__
double procMiB(const char *file, const std::string &key)
{
    std::ifstream in(file);
    for (std::string line; std::getline(in, line);)
        if (line.starts_with(key))
            return std::stod(line.substr(key.size())) / 1024.0;
    return 0;
}
void resetPeakRss()
{
    std::ofstream("/proc/self/clear_refs") << "5";
}
#else
double procMiB(const char *, const std::string &)
{
    return 0;
}
void resetPeakRss() {}
#endif

class GuiGaps {
public:
    GuiGaps()
    {
        m_clock.start();
        m_ticker.setTimerType(Qt::PreciseTimer);
        m_ticker.setInterval(1);
        QObject::connect(&m_ticker, &QTimer::timeout, [this] {
            const qint64 now = m_clock.nsecsElapsed();
            const double gap = static_cast<double>(now - m_last) / 1e6;
            m_worst = std::max(m_worst, gap);
            if (m_recording)
                m_all.push_back(gap);
            m_last = now;
        });
        m_ticker.start();
    }
    void restart()
    {
        m_last = m_clock.nsecsElapsed();
        m_worst = 0;
    }
    double worstMs() const { return m_worst; }
    void record(bool on)
    {
        m_recording = on;
        if (on)
            m_all.clear();
    }
    std::vector<double> sorted() const
    {
        auto all = m_all;
        std::ranges::sort(all);
        return all;
    }

private:
    QElapsedTimer m_clock;
    QTimer m_ticker;
    qint64 m_last = 0;
    double m_worst = 0;
    bool m_recording = false;
    std::vector<double> m_all;
};

}

int main(int argc, char **argv)
{
    QCoreApplication app(argc, argv);
    if (argc != 4) {
        std::cerr << "usage: hikari_overlay_zoom_perf <report.json> <reference-hosts.json> <1080p-fixture.mkv>\n";
        return 2;
    }
    backends::FfmsIndexedSource source{QStringLiteral(HIKARI_MEDIA_HELPER)};
    backends::LibassRenderer renderer;
    VideoSession video{source, renderer};
    Presenter presenter;
    video.setPresenter(&presenter);
    video.setFrameWorker([](std::function<void()> task) {
        QMetaObject::invokeMethod(QCoreApplication::instance(), std::move(task), Qt::QueuedConnection);
    });
    video.setFonts({{"Titillium Web", perf::testFont()}});
    video.setSubtitles(perf::heavyScript());
    video.open(argv[3]);
    if (!waitFor([&] { return video.state() == VideoSession::State::Ready; }))
        return 1;
    video.showFrame(video.frameCount() / 2);
    if (!waitFor([&] { return presenter.presented > 0 && video.currentFrame() == video.frameCount() / 2; }))
        return 1;
    viewAtZoom(video, 1.0);

    GuiGaps gaps;
    // 1x to 8x and back in 20 steps of 8^(1/10).
    int step = 0;
    std::vector<double> busyMs;
    const auto zoomStep = [&] {
        const int k = step++ % 20;
        const double zoom = std::pow(8.0, (k < 10 ? k + 1 : 19 - k) / 10.0);
        const int before = presenter.presented;
        gaps.restart();
        viewAtZoom(video, zoom);
        if (!waitFor([&] { return presenter.presented > before; }))
            std::abort();
        busyMs.push_back(gaps.worstMs());
    };
    resetPeakRss();
    const double zoomBaseMiB = procMiB("/proc/self/status", "VmRSS:");
    auto zoom = perf::run({"application.video.overlay_zoom_step", 5, 200, perf::kWarmWarmup, zoomStep});
    busyMs.erase(busyMs.begin(), busyMs.end() - 5 * 200);
    std::ranges::sort(busyMs);
    zoom.observations["guiBusyMsP95"] = perf::nearestRank(busyMs, 95);
    zoom.observations["guiBusyMsMax"] = busyMs.back();
    zoom.observations["peakGrowthMiB"] = procMiB("/proc/self/status", "VmHWM:") - zoomBaseMiB;

    // A 5 s splitter drag at 1x: one new view size every 16 ms, 1000 px wide to 700 and back.
    while (step % 20 != 0)
        zoomStep();
    viewAtZoom(video, 1.0);
    waitFor([] { return false; }, 500);
    resetPeakRss();
    const double dragBaseMiB = procMiB("/proc/self/status", "VmRSS:");
    perf::BenchmarkResult drag;
    drag.name = "application.video.overlay_drag";
    std::vector<double> settleMs;
    for (int run = 0; run < 3; ++run) {
        int size = 0;
        QTimer dragger;
        dragger.setTimerType(Qt::PreciseTimer);
        dragger.setInterval(16);
        QElapsedTimer last;
        int presentedBeforeLast = 0;
        QObject::connect(&dragger, &QTimer::timeout, [&] {
            const int width = kViewWidth - (size < 150 ? 2 * size : 2 * (300 - size + 1));
            const int height = static_cast<int>(std::lround(width * 0.5625));
            last.start();
            presentedBeforeLast = presenter.presented;
            setView(video, width, height, {0, 0, width, height});
            if (++size == 300)
                dragger.stop();
        });
        gaps.record(true);
        dragger.start();
        waitFor([&] { return !dragger.isActive(); });
        if (!waitFor([&] { return presenter.presented > presentedBeforeLast; }))
            return 1;
        settleMs.push_back(static_cast<double>(last.nsecsElapsed()) / 1e6);
        gaps.record(false);
        const auto all = gaps.sorted();
        drag.observations["run" + std::to_string(run) + "GuiGapMsP95"] = perf::nearestRank(all, 95);
        drag.observations["run" + std::to_string(run) + "GuiGapMsMax"] = all.back();
    }
    std::ranges::sort(settleMs);
    drag.observations["settleMsMedian"] = settleMs[1];
    drag.observations["peakGrowthMiB"] = procMiB("/proc/self/status", "VmHWM:") - dragBaseMiB;
    drag.observations["pssMiBAfter"] = procMiB("/proc/self/smaps_rollup", "Pss:");

    const auto host = perf::currentHost();
    const bool calibrated = perf::isCalibrated(host, argv[2]);
    const std::vector<perf::BenchmarkResult> results{zoom, drag};
    if (!perf::writeReport(argv[1], host, calibrated, results))
        return 1;
    for (const auto &r : results) {
        std::cout << r.name << ":";
        for (const auto &s : r.runs)
            std::cout << " p95/p99 " << s.p95Us << '/' << s.p99Us;
        for (const auto &[key, value] : r.observations)
            std::cout << "  " << key << " " << value;
        std::cout << "\n";
    }
    std::cout << (calibrated ? "calibrated host\n" : "uncalibrated host: observations only\n");
    return 0;
}
