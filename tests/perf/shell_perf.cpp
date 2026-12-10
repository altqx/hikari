#include "generated_scripts.h"
#include "perf_harness.h"

#include "docking.h"
#include "freed_memory.h"
#include "line_editor_controller.h"
#include "line_grid.h"
#include "theme.h"
#include "visual_tools_controller.h"
#include "hikari/app/application.h"
#include "hikari/application/visual_tools.h"
#include "hikari/backends/process_metrics.h"

#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QFileInfo>
#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QQuickItem>
#include <QQuickWindow>
#include <QThreadPool>
#include <QTimer>
#include <QtQml/qqmlextensionplugin.h>
#include <QtTest>
#include <qpa/qwindowsysteminterface.h>

#if defined(__GLIBC__)
#include <malloc.h>
#endif

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <functional>
#include <iostream>
#include <memory>
#include <mutex>
#include <numbers>
#include <set>
#include <stdexcept>
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>

Q_IMPORT_QML_PLUGIN(Hikari_UiPlugin)

using namespace hikari;

namespace {

using Clock = std::chrono::steady_clock;
constexpr int kFrameTimeoutMs = 60'000;

std::int64_t nowNs()
{
    return std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now().time_since_epoch()).count();
}

bool waitUntil(const std::function<bool()> &done, int timeoutMs = kFrameTimeoutMs)
{
    QElapsedTimer timer;
    timer.start();
    while (!done()) {
        if (timer.elapsed() > timeoutMs)
            return false;
        QCoreApplication::processEvents(QEventLoop::WaitForMoreEvents, 5);
    }
    return true;
}

// Counts a signal and stamps its last emission on the emitting thread (the render thread for frameSwapped).
class Stamps {
public:
    template <typename Sender, typename Signal> Stamps(Sender *sender, Signal signal)
    {
        m_connection = QObject::connect(
            sender, signal, sender,
            [this] {
                m_lastNs.store(nowNs());
                m_count.fetch_add(1);
            },
            Qt::DirectConnection);
    }
    ~Stamps() { QObject::disconnect(m_connection); }
    int count() const { return m_count.load(); }
    std::int64_t lastNs() const { return m_lastNs.load(); }
    bool waitPast(int seen, int timeoutMs = kFrameTimeoutMs) const
    {
        return waitUntil([&] { return count() > seen; }, timeoutMs);
    }

private:
    QMetaObject::Connection m_connection;
    std::atomic<int> m_count{0};
    std::atomic<std::int64_t> m_lastNs{0};
};

// Every frameSwapped time, written by the render thread and read by the GUI thread.
class FrameLog {
public:
    explicit FrameLog(QQuickWindow *window)
        : m_ns(1 << 18)
    {
        m_connection = QObject::connect(
            window, &QQuickWindow::frameSwapped, window,
            [this] {
                const std::size_t n = m_count.load(std::memory_order_relaxed);
                if (n < m_ns.size()) {
                    m_ns[n] = nowNs();
                    m_count.store(n + 1, std::memory_order_release);
                }
            },
            Qt::DirectConnection);
    }
    ~FrameLog() { QObject::disconnect(m_connection); }
    std::vector<std::int64_t> between(std::int64_t from, std::int64_t to) const
    {
        const std::size_t n = m_count.load(std::memory_order_acquire);
        std::vector<std::int64_t> out;
        for (std::size_t i = 0; i < n; ++i)
            if (m_ns[i] >= from && m_ns[i] <= to)
                out.push_back(m_ns[i]);
        return out;
    }
    std::int64_t last() const
    {
        const std::size_t n = m_count.load(std::memory_order_acquire);
        return n ? m_ns[n - 1] : 0;
    }

private:
    QMetaObject::Connection m_connection;
    std::vector<std::int64_t> m_ns;
    std::atomic<std::size_t> m_count{0};
};

class Shell {
public:
    explicit Shell(const QString &root)
    {
        QDir(root).removeRecursively();
        QDir().mkpath(root);
        app::Application::Options options;
        options.settingsFile = root + QStringLiteral("/settings.toml");
        options.recoveryDir = root + QStringLiteral("/Recovery");
        options.playbackAudio = false;
        options.spellingBackend = {};
        application = std::make_unique<app::Application>(options);
        engine = std::make_unique<QQmlApplicationEngine>();
        ui::attachDocking(*engine);
        engine->setInitialProperties(application->qmlProperties());
        engine->loadFromModule("Hikari.Ui", "Main");
        if (engine->rootObjects().isEmpty())
            throw std::runtime_error("Main.qml did not load");
        window = qobject_cast<QQuickWindow *>(engine->rootObjects().first());
        if (!window || !QTest::qWaitForWindowExposed(window))
            throw std::runtime_error("the main window did not show");
        swaps = std::make_unique<Stamps>(window, &QQuickWindow::frameSwapped);
        waitUntil([this] { return window->property("sideBarsLoaded").toBool(); });
    }
    ~Shell()
    {
        swaps.reset();
        engine.reset();
        application.reset();
    }

    QQuickItem *item(const char *name) const { return window->findChild<QQuickItem *>(QLatin1String(name)); }
    ui::LineGrid *grid() const { return qobject_cast<ui::LineGrid *>(item("editingGrid")); }

    // Asks for a frame and waits for the first swap after the event queue's current work.
    std::int64_t nextFrameNs()
    {
        bool drained = false;
        QTimer::singleShot(0, window, [&drained] { drained = true; });
        if (!waitUntil([&] { return drained; }))
            throw std::runtime_error("the event queue did not drain");
        const int seen = swaps->count();
        window->update();
        if (!swaps->waitPast(seen))
            throw std::runtime_error("no frame was swapped");
        return swaps->lastNs();
    }

    void settle(int ms)
    {
        QElapsedTimer t;
        t.start();
        while (t.elapsed() < ms)
            QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
    }

    std::unique_ptr<app::Application> application;
    std::unique_ptr<QQmlApplicationEngine> engine;
    QQuickWindow *window = nullptr;
    std::unique_ptr<Stamps> swaps;
};

struct Options {
    std::string report, referenceHosts, work, video, video1080;
    int memoryCycles = 30;
    // 500 once PERF-1 #1676 stops keeping a whole Document per step; 20 fits a test run today.
    int undoSteps = 20;
    int tabSwitches = perf::kMinimumFreshSamples;
    std::set<std::string> only;
    bool wanted(const std::string &group) const { return only.empty() || only.contains(group); }
};

QString writeScript(const Options &options, const std::string &name, int lines, perf::ScriptKind kind)
{
    const QString path = QString::fromStdString(options.work + "/scripts/" + name + ".ass");
    if (!QFile::exists(path)) {
        QDir().mkpath(QFileInfo(path).absolutePath());
        QFile file(path);
        const std::string bytes = perf::generatedAss(lines, kind);
        if (!file.open(QIODevice::WriteOnly) || file.write(bytes.data(), qint64(bytes.size())) != qint64(bytes.size()))
            throw std::runtime_error("could not write " + path.toStdString());
    }
    return path;
}

// Open → the Grid painted the new Document and that frame was swapped. 20 samples in one process: W, warm process.
perf::FreshResult openBySize(Shell &shell, const Options &options, int lines)
{
    const std::string name = "app.open." + std::to_string(lines / 1000) + "k";
    const QString path = writeScript(options, "mixed-" + std::to_string(lines), lines, perf::ScriptKind::Mixed);
    std::vector<double> painted, shown;
    perf::FreshResult result{name, 0, {}, {}, {}, {}, {}, true};
    for (int sample = 0; sample < perf::kMinimumFreshSamples; ++sample) {
        ui::LineGrid *grid = shell.grid();
        Stamps paints(grid, &ui::LineGrid::painted);
        const int swapsBefore = shell.swaps->count();
        const std::int64_t start = nowNs();
        if (!shell.application->openFile(path) || !paints.waitPast(0)) {
            ++result.failures;
            continue;
        }
        const std::int64_t paintedNs = paints.lastNs();
        if (!waitUntil([&] { return shell.swaps->count() > swapsBefore && shell.swaps->lastNs() >= paintedNs; })) {
            ++result.failures;
            continue;
        }
        painted.push_back(double(paintedNs - start) / 1e6);
        shown.push_back(double(shell.swaps->lastNs() - start) / 1e6);
        shell.application->closeEditingTarget();
        shell.nextFrameNs();
    }
    result.spans.push_back({"openFile", "grid_painted", perf::distributionOf(painted)});
    result.spans.push_back({"openFile", "grid_frame_swapped", perf::distributionOf(shown)});
    return result;
}

void showMiddleLine(Shell &shell)
{
    const auto lines = shell.application->shell().displayedLines();
    if (lines.empty() || !shell.application->editor().showLine(lines[lines.size() / 2].value))
        throw std::runtime_error("no Line to edit");
    shell.nextFrameNs();
}

enum class Typing { Keys, Controller };

// One character into the edit box → the queued refresh ran → the next frame was swapped. Keys go through the
// QML edit box; Controller calls LineEditorController::textEdited as the edit box does, whatever layout is shown.
perf::BenchmarkResult keystrokes(Shell &shell, const std::string &name, Typing typing)
{
    ui::LineEditorController &editor = shell.application->editor();
    QQuickItem *text = shell.item("lineText");
    if (typing == Typing::Keys && !text)
        throw std::runtime_error("no lineText item");
    int typed = 0;
    const auto focusEnd = [&] {
        if (typing != Typing::Keys)
            return;
        text->forceActiveFocus();
        text->setProperty("cursorPosition", text->property("length"));
    };
    focusEnd();
    return perf::run({name, 5, 200, perf::kWarmWarmup,
                      [&] {
                          const QString before = editor.text();
                          const QChar letter = QChar(u'a' + typed % 26);
                          if (typing == Typing::Keys)
                              QTest::keyClick(shell.window, Qt::Key(Qt::Key_A + typed % 26));
                          else
                              editor.textEdited(before + letter, int(before.size()) + 1);
                          ++typed;
                          shell.nextFrameNs();
                          if (editor.text() == before)
                              throw std::runtime_error(name + ": the character did not reach the edit box");
                      },
                      [&] {
                          if (typed % 50 != 0)
                              return;
                          editor.discard();
                          shell.nextFrameNs();
                          focusEnd();
                      }});
}

// One-line commits through the editor controller, each one undo step.
void commitSteps(Shell &shell, int steps)
{
    ui::LineEditorController &editor = shell.application->editor();
    for (int i = 0; i < steps; ++i) {
        const QString before = editor.text();
        editor.textEdited(before + QChar(u'a' + i % 26), int(before.size()) + 1);
        editor.commit();
    }
    shell.nextFrameNs();
}

// Two tabs, each a 50k script with H commits; selectTab → the Grid painted the other tab, and that frame was swapped.
perf::FreshResult tabSwitch(Shell &shell, const Options &options)
{
    constexpr int kPrimingSwitches = 2;
    for (const char *name : {"mixed-50000", "mixed-50000-b"}) {
        if (!shell.application->openInTab(writeScript(options, name, 50'000, perf::ScriptKind::Mixed)))
            throw std::runtime_error("tab switch: open failed");
        showMiddleLine(shell);
        commitSteps(shell, options.undoSteps);
    }
    if (shell.application->currentTab() != 1)
        throw std::runtime_error("tab switch: the second script is not the second tab");
    std::vector<double> painted, shown;
    perf::FreshResult result{"app.tab_switch.50k", 0, {}, {}, {}, {}, {}, true, {}};
    const auto privateMiB = [] {
        return double(backends::processMemory(backends::currentProcessId()).privateBytes) / 1048576.0;
    };
    double privateAfterPriming = 0;
    const int switches = kPrimingSwitches + options.tabSwitches;
    for (int i = 0; i < switches; ++i) {
        const int target = shell.application->currentTab() == 0 ? 1 : 0;
        Stamps paints(shell.grid(), &ui::LineGrid::painted);
        const int swapsBefore = shell.swaps->count();
        const std::int64_t start = nowNs();
        shell.application->selectTab(target);
        const bool switched = shell.application->currentTab() == target && paints.waitPast(0);
        const std::int64_t paintedNs = paints.lastNs();
        if (!switched
            || !waitUntil([&] { return shell.swaps->count() > swapsBefore && shell.swaps->lastNs() >= paintedNs; })) {
            if (i >= kPrimingSwitches)
                ++result.failures;
            continue;
        }
        shell.nextFrameNs();
        if (i == kPrimingSwitches - 1)
            privateAfterPriming = privateMiB();
        if (i < kPrimingSwitches)
            continue;
        if (const int timed = i - kPrimingSwitches + 1; timed % perf::kMinimumFreshSamples == 0)
            result.observations["privateMiBAtSwitch" + std::to_string(timed)] = privateMiB();
        painted.push_back(double(paintedNs - start) / 1e6);
        shown.push_back(double(shell.swaps->lastNs() - start) / 1e6);
    }
    const double privateFinal = privateMiB();
    result.spans.push_back({"selectTab", "grid_painted", perf::distributionOf(painted)});
    result.spans.push_back({"selectTab", "grid_frame_swapped", perf::distributionOf(shown)});
    result.observations["undoStepsPerTab"] = options.undoSteps;
    result.observations["privateMiBAfterPriming"] = privateAfterPriming;
    result.observations["privateMiBFinal"] = privateFinal;
    result.observations["growthMiBPerSwitch"] = (privateFinal - privateAfterPriming) / options.tabSwitches;
    return result;
}

// MouseMove and release events as the window receives them, before Qt Quick delivers them.
class MoveLog : public QObject {
public:
    struct Seen {
        QPointF at;
        std::int64_t ns;
    };
    std::vector<Seen> moves;
    std::int64_t releaseNs = 0;

protected:
    bool eventFilter(QObject *, QEvent *event) override
    {
        if (event->type() == QEvent::MouseMove)
            moves.push_back({static_cast<QMouseEvent *>(event)->position(), nowNs()});
        else if (event->type() == QEvent::MouseButtonRelease)
            releaseNs = nowNs();
        return false;
    }
};

struct DragRun {
    std::vector<QPointF> points;
    std::vector<std::int64_t> injectNs;
    std::int64_t releaseNs = 0;
};

std::int64_t pointKey(QPointF p)
{
    return (std::int64_t(std::llround(p.x() * 1024)) << 32) ^ std::int64_t(std::llround(p.y() * 1024));
}

// Press on the handle, one 150 px circle that starts and ends there over durationMs, release. Events come from another
// thread through the asynchronous window-system queue, as a device's do, so they back up while the GUI thread is busy.
DragRun injectDrag(Shell &shell, QPointF handle, int hz, int durationMs)
{
    constexpr double kRadius = 150;
    QWindow *window = shell.window;
    const QPointF global = QPointF(window->mapToGlobal(QPoint(0, 0)));
    DragRun run;
    const int moves = hz * durationMs / 1000;
    run.points.reserve(std::size_t(moves));
    run.injectNs.reserve(std::size_t(moves));
    std::atomic<bool> done{false};
    std::thread injector([&] {
        using QWSI = QWindowSystemInterface;
        const auto send = [&](QPointF at, Qt::MouseButtons buttons, Qt::MouseButton button, QEvent::Type type) {
            const std::int64_t ns = nowNs();
            QWSI::handleMouseEvent<QWSI::AsynchronousDelivery>(window, ulong(ns / 1'000'000), at, at + global, buttons,
                                                               button, type);
            return ns;
        };
        send(handle, Qt::NoButton, Qt::NoButton, QEvent::MouseMove);
        std::this_thread::sleep_for(std::chrono::milliseconds(100));
        send(handle, Qt::LeftButton, Qt::LeftButton, QEvent::MouseButtonPress);
        std::this_thread::sleep_for(std::chrono::milliseconds(100));
        const auto period = std::chrono::nanoseconds(1'000'000'000 / hz);
        const auto start = Clock::now();
        for (int i = 1; i <= moves; ++i) {
            std::this_thread::sleep_until(start + i * period);
            const double angle = 2 * std::numbers::pi * i / moves;
            const QPointF at = handle + QPointF(kRadius * (std::cos(angle) - 1), kRadius * std::sin(angle));
            run.points.push_back(at);
            run.injectNs.push_back(send(at, Qt::LeftButton, Qt::NoButton, QEvent::MouseMove));
        }
        run.releaseNs = send(run.points.back(), Qt::NoButton, Qt::LeftButton, QEvent::MouseButtonRelease);
        done = true;
    });
    waitUntil([&] { return done.load(); });
    injector.join();
    return run;
}

// The centre of the first named handle found on a 4 px grid over the overlay, in window coordinates.
QPointF findHandle(Shell &shell)
{
    QQuickItem *pointer = shell.item("visualPointer");
    if (!pointer)
        throw std::runtime_error("no visualPointer item");
    ui::VisualToolsController &tools = shell.application->visualTools();
    int handle = -1;
    QPointF sum;
    int hits = 0;
    for (qreal y = 0; y < pointer->height(); y += 4)
        for (qreal x = 0; x < pointer->width(); x += 4) {
            const int at = tools.handleAt(x, y);
            if (at < 0 || (handle >= 0 && at != handle))
                continue;
            handle = at;
            sum += QPointF(x, y);
            ++hits;
        }
    if (!hits) {
        const QRectF video = tools.videoRect();
        throw std::runtime_error("overlay drag: no handle on the overlay (pointer " + std::to_string(pointer->width()) +
                                 "x" + std::to_string(pointer->height()) + ", family " +
                                 std::to_string(tools.activeFamily()) + ", video rect " +
                                 std::to_string(video.width()) + "x" + std::to_string(video.height()) +
                                 ", overlay items " + std::to_string(tools.overlay().size()) + ", warning '" +
                                 tools.warning().toStdString() + "')");
    }
    return pointer->mapToScene(sum / hits);
}

// OVERLAY-1: presented-frame intervals while a handle is dragged with moves injected at `hz`; five runs after one
// unmeasured drag. Each drag is undone so every run starts from the same Line.
perf::BenchmarkResult overlayDrag(Shell &shell, application::visual::Family family, const std::string &tool, int hz,
                                  int durationMs)
{
    constexpr int kRuns = 5;
    ui::VisualToolsController &tools = shell.application->visualTools();
    if (tools.activeFamily() != int(family))
        tools.selectFamily(int(family));
    shell.nextFrameNs();
    const QPointF handle = findHandle(shell);
    FrameLog frames(shell.window);
    MoveLog log;
    shell.window->installEventFilter(&log);
    perf::BenchmarkResult result{"app.overlay_drag." + tool + "." + std::to_string(hz) + "hz",
                                 std::chrono::milliseconds(0), {}, 0, {}};
    std::vector<double> delivered, perFrame, queueP95Ms, idleMs, framesPerRun, updatesPerMove;
    for (int r = 0; r <= kRuns; ++r) {
        log.moves.clear();
        log.releaseNs = 0;
        const std::int64_t frameBeforeDrag = frames.last();
        int overlayUpdates = 0;
        const auto counting = QObject::connect(&tools, &ui::VisualToolsController::overlayChanged, &tools,
                                               [&] { ++overlayUpdates; });
        const DragRun run = injectDrag(shell, handle, hz, durationMs);
        if (!waitUntil([&] { return log.releaseNs != 0; }))
            throw std::runtime_error(result.name + ": the release never arrived");
        std::int64_t lastFrame = frames.last();
        waitUntil(
            [&] {
                shell.settle(300);
                const bool idle = frames.last() == lastFrame;
                lastFrame = frames.last();
                return idle;
            },
            10'000);
        const std::int64_t idleNs = frames.last();
        QObject::disconnect(counting);
        if (!shell.application->editor().undo())
            throw std::runtime_error(result.name + ": the drag left nothing to undo");
        shell.nextFrameNs();
        if (r == 0)
            continue;
        std::unordered_map<std::int64_t, std::size_t> index;
        for (std::size_t i = 0; i < run.points.size(); ++i)
            index.emplace(pointKey(run.points[i]), i);
        std::vector<double> queue;
        for (const auto &seen : log.moves)
            if (const auto found = index.find(pointKey(seen.at)); found != index.end())
                queue.push_back(double(seen.ns - run.injectNs[found->second]) / 1e3);
        const auto swapped = frames.between(frameBeforeDrag, idleNs);
        const std::size_t dragFrames = swapped.empty() ? 0 : swapped.size() - 1;
        std::vector<double> intervals;
        for (std::size_t i = 1; i < swapped.size(); ++i)
            intervals.push_back(double(swapped[i] - swapped[i - 1]) / 1e3);
        result.runs.push_back(perf::statsOf(std::move(intervals)));
        delivered.push_back(double(queue.size()));
        updatesPerMove.push_back(queue.empty() ? 0 : double(overlayUpdates) / double(queue.size()));
        perFrame.push_back(dragFrames ? double(queue.size()) / double(dragFrames) : 0);
        queueP95Ms.push_back(perf::statsOf(std::move(queue)).p95Us / 1e3);
        idleMs.push_back(double(std::max<std::int64_t>(idleNs - run.releaseNs, 0)) / 1e6);
        framesPerRun.push_back(double(dragFrames));
    }
    shell.window->removeEventFilter(&log);
    const auto mean = [](const std::vector<double> &v) {
        double sum = 0;
        for (const double x : v)
            sum += x;
        return v.empty() ? 0 : sum / double(v.size());
    };
    result.p95SpreadPercent = perf::p95SpreadPercent(result.runs);
    result.observations["dragMs"] = durationMs;
    result.observations["movesInjectedPerRun"] = hz * durationMs / 1000;
    result.observations["overlayUpdatesPerMove"] = mean(updatesPerMove);
    result.observations["movesDeliveredPerRun"] = mean(delivered);
    result.observations["framesPerRun"] = mean(framesPerRun);
    result.observations["movesPerFrame"] = mean(perFrame);
    result.observations["queueDelayP95MsWorstRun"] = *std::ranges::max_element(queueP95Ms);
    result.observations["releaseToIdleMsWorstRun"] = *std::ranges::max_element(idleMs);
    return result;
}

constexpr int kSignStartMs = 12'000;
constexpr int kSignEndMs = 13'500;

// G with the audit's sign at frame 300 of the 1080p clip, which the active Line becomes, paused on that frame.
void openOverlayScene(Shell &shell, const Options &options)
{
    const QString path = QString::fromStdString(options.work + "/scripts/overlay-50000.ass");
    if (!QFile::exists(path)) {
        QDir().mkpath(QFileInfo(path).absolutePath());
        QFile file(path);
        const std::string bytes = perf::generatedAss(50'000, perf::ScriptKind::Mixed) +
                                  "Dialogue: 1,0:00:12.00,0:00:13.50,Default,,0,0,0,,"
                                  "{\\an5\\pos(960,540)\\fs72\\bord4\\blur3}Overlay drag probe\n";
        if (!file.open(QIODevice::WriteOnly) || file.write(bytes.data(), qint64(bytes.size())) != qint64(bytes.size()))
            throw std::runtime_error("could not write " + path.toStdString());
    }
    shell.window->resize(1536, 768);
    if (!shell.application->openFile(path))
        throw std::runtime_error("overlay drag: open failed");
    shell.application->video().openVideo(QString::fromStdString(options.video1080));
    if (!waitUntil([&] { return shell.application->video().hasVideo(); }))
        throw std::runtime_error("overlay drag: the video did not open");
    const auto lines = shell.application->shell().displayedLines();
    if (lines.empty() || !shell.application->editor().showLine(lines.back().value))
        throw std::runtime_error("overlay drag: no sign Line");
    auto &video = shell.application->video();
    shell.settle(200);
    if (!video.goToLineStart())
        throw std::runtime_error("overlay drag: the video has no times for the sign Line");
    if (!waitUntil([&] { return video.timeMs() >= kSignStartMs && video.timeMs() < kSignEndMs; }))
        throw std::runtime_error("overlay drag: the video is at " + std::to_string(video.timeMs()) +
                                 " ms, not on the sign Line");
    shell.settle(1'000);
    shell.nextFrameNs();
}

double fittedSlope(const std::vector<double> &values)
{
    const double n = double(values.size());
    double sx = 0, sy = 0, sxy = 0, sxx = 0;
    for (std::size_t i = 0; i < values.size(); ++i) {
        sx += double(i);
        sy += values[i];
        sxy += double(i) * values[i];
        sxx += double(i) * double(i);
    }
    const double d = n * sxx - sx * sx;
    return d == 0 ? 0 : (n * sxy - sx * sy) / d;
}

// The contract's memory cycle: 5 priming cycles, then the measured ones; each opens G and V, edits, closes, rests 5 s.
perf::BenchmarkResult memoryCycle(Shell &shell, const Options &options)
{
    constexpr int kPriming = 5;
    const QString script = writeScript(options, "mixed-50000", 50'000, perf::ScriptKind::Mixed);
    std::vector<double> pss;
    std::vector<double> trimMs;
    std::mutex trimMsLock;
    ui::freed_memory::setReturn([&trimMs, &trimMsLock] {
        QElapsedTimer took;
        took.start();
#if defined(__GLIBC__)
        malloc_trim(0);
#endif
        const std::scoped_lock lock(trimMsLock);
        trimMs.push_back(double(took.nsecsElapsed()) / 1e6);
    });
    QElapsedTimer clock;
    clock.start();
    qint64 lastTick = 0;
    double worstGapMs = 0;
    QTimer ticker;
    ticker.setTimerType(Qt::PreciseTimer);
    ticker.setInterval(1);
    QObject::connect(&ticker, &QTimer::timeout, [&] {
        const qint64 now = clock.nsecsElapsed();
        worstGapMs = std::max(worstGapMs, double(now - lastTick) / 1e6);
        lastTick = now;
    });
    std::vector<double> settleGapMs;
    for (int cycle = 0; cycle < kPriming + options.memoryCycles; ++cycle) {
        if (!shell.application->openFile(script))
            throw std::runtime_error("memory cycle: open failed");
        if (!options.video.empty()) {
            shell.application->video().openVideo(QString::fromStdString(options.video));
            if (!waitUntil([&] { return shell.application->video().hasVideo(); }))
                throw std::runtime_error("memory cycle: the video did not open");
        }
        showMiddleLine(shell);
        QQuickItem *text = shell.item("lineText");
        text->forceActiveFocus();
        for (int k = 0; k < 10; ++k)
            QTest::keyClick(shell.window, Qt::Key(Qt::Key_A + k));
        shell.application->editor().commit();
        shell.nextFrameNs();
        shell.application->closeEditingTarget();
        lastTick = clock.nsecsElapsed();
        worstGapMs = 0;
        ticker.start();
        shell.settle(5'000);
        ticker.stop();
        settleGapMs.push_back(worstGapMs);
        const auto memory = backends::processMemory(backends::currentProcessId());
        if (cycle >= kPriming - 1)
            pss.push_back(double(memory.privateBytes) / 1048576.0);
    }
    QThreadPool::globalInstance()->waitForDone();
    ui::freed_memory::setReturn({});
    perf::BenchmarkResult result{"app.memory_cycle.G_V", std::chrono::milliseconds(0), {}, 0, {}};
    result.observations["peakResidentMiB"] =
        double(backends::processMemory(backends::currentProcessId()).peakResidentBytes) / 1048576.0;
    result.observations["arenas"] = ui::freed_memory::arenas();
    result.observations["trims"] = double(trimMs.size());
    if (!trimMs.empty()) {
        std::ranges::sort(trimMs);
        result.observations["trimMsP50"] = perf::nearestRank(trimMs, 50);
        result.observations["trimMsMax"] = trimMs.back();
    }
    std::ranges::sort(settleGapMs);
    result.observations["settleGuiGapMsP50"] = perf::nearestRank(settleGapMs, 50);
    result.observations["settleGuiGapMsMax"] = settleGapMs.back();
    result.observations["cycles"] = options.memoryCycles;
    result.observations["privateMiBAfterPriming"] = pss.front();
    result.observations["privateMiBFinal"] = pss.back();
    result.observations["finalGrowthMiB"] = pss.back() - pss.front();
    const std::vector<double> lastTen(pss.end() - std::min<std::size_t>(10, pss.size()), pss.end());
    result.observations["fittedMiBPerCycleLast10"] = fittedSlope(lastTen);
    return result;
}

void print(const perf::BenchmarkResult &r)
{
    std::cout << r.name << ":";
    if (!r.runs.empty()) {
        std::cout << " p95 per run (us):";
        for (const auto &s : r.runs)
            std::cout << ' ' << s.p95Us;
        std::cout << "  spread " << r.p95SpreadPercent << "%";
    }
    for (const auto &[key, value] : r.observations)
        std::cout << "  " << key << " " << value;
    std::cout << "\n";
}

void print(const perf::FreshResult &r)
{
    std::cout << r.name << ": " << r.failures << " failed";
    for (const auto &span : r.spans)
        std::cout << "\n  " << span.from << " -> " << span.to << ": p50 " << span.ms.p50 << " ms, p95 " << span.ms.p95
                  << " ms, max " << span.ms.max << " ms (" << span.ms.samples << " samples)";
    for (const auto &[key, value] : r.observations)
        std::cout << "\n  " << key << " " << value;
    std::cout << "\n";
}

}

int main(int argc, char **argv)
{
    QGuiApplication app(argc, argv);
    Options options;
    std::vector<std::string> positional;
    const QStringList arguments = QCoreApplication::arguments();
    for (qsizetype i = 1; i < arguments.size(); ++i) {
        const QString &a = arguments[i];
        const auto next = [&] { return i + 1 < arguments.size() ? arguments[++i].toStdString() : std::string(); };
        if (a == QLatin1String("--work"))
            options.work = next();
        else if (a == QLatin1String("--video"))
            options.video = next();
        else if (a == QLatin1String("--video-1080p"))
            options.video1080 = next();
        else if (a == QLatin1String("--memory-cycles"))
            options.memoryCycles = std::stoi(next());
        else if (a == QLatin1String("--undo-steps"))
            options.undoSteps = std::stoi(next());
        else if (a == QLatin1String("--tab-switches"))
            options.tabSwitches = std::max(std::stoi(next()), perf::kMinimumFreshSamples);
        else if (a == QLatin1String("--only"))
            for (const QString &group : QString::fromStdString(next()).split(u',', Qt::SkipEmptyParts))
                options.only.insert(group.toStdString());
        else
            positional.push_back(a.toStdString());
    }
    if (positional.size() != 2 || options.work.empty()) {
        std::cerr << "usage: hikari_perf_shell <report.json> <reference-hosts.json> --work <dir> [--video <file>]"
                     " [--video-1080p <file>] [--memory-cycles N] [--undo-steps N] [--tab-switches N]"
                     " [--only open,editor,live,memory,tabs,overlay]\n";
        return 2;
    }
    options.report = positional[0];
    options.referenceHosts = positional[1];
    ui::theme::chooseControlsStyle();
    std::vector<perf::BenchmarkResult> benchmarks;
    std::vector<perf::FreshResult> sampled;
    bool overlayFailed = false;
    try {
        if (options.wanted("open")) {
            Shell shell(QString::fromStdString(options.work + "/open"));
            for (const int lines : {1'000, 10'000, 50'000, 200'000})
                sampled.push_back(openBySize(shell, options, lines));
        }
        if (options.wanted("editor")) {
            Shell shell(QString::fromStdString(options.work + "/editor"));
            shell.application->openFile(writeScript(options, "mixed-50000", 50'000, perf::ScriptKind::Mixed));
            showMiddleLine(shell);
            benchmarks.push_back(keystrokes(shell, "app.editor.keystroke.50k", Typing::Keys));
        }
        if (options.wanted("live") && !options.video.empty()) {
            Shell shell(QString::fromStdString(options.work + "/live"));
            shell.application->openFile(writeScript(options, "karaoke-20000", 20'000, perf::ScriptKind::Karaoke));
            shell.application->video().openVideo(QString::fromStdString(options.video));
            if (!waitUntil([&] { return shell.application->video().hasVideo(); }))
                throw std::runtime_error("the video did not open");
            showMiddleLine(shell);
            benchmarks.push_back(keystrokes(shell, "app.live_edit.keystroke.20k", Typing::Controller));
        }
        if (options.wanted("tabs")) {
            Shell shell(QString::fromStdString(options.work + "/tabs"));
            sampled.push_back(tabSwitch(shell, options));
        }
        if (options.wanted("overlay") && !options.video1080.empty()) {
            using application::visual::Family;
            Shell shell(QString::fromStdString(options.work + "/overlay"));
            openOverlayScene(shell, options);
            const std::pair<Family, const char *> tools[] = {{Family::Position, "position"}, {Family::Scale, "scale"}};
            constexpr std::pair<int, int> kRates[] = {{1'000, 500}, {125, 2'000}};
            for (const auto &[family, tool] : tools)
                for (const auto &[hz, durationMs] : kRates)
                    try {
                        benchmarks.push_back(overlayDrag(shell, family, tool, hz, durationMs));
                    } catch (const std::exception &e) {
                        std::cerr << "hikari_perf_shell: " << e.what() << "\n";
                        overlayFailed = true;
                    }
        }
        if (options.wanted("memory")) {
            Shell shell(QString::fromStdString(options.work + "/memory"));
            benchmarks.push_back(memoryCycle(shell, options));
        }
    } catch (const std::exception &e) {
        std::cerr << "hikari_perf_shell: " << e.what() << "\n";
        return 1;
    }
    const auto host = perf::currentHost();
    const bool calibrated = perf::isCalibrated(host, options.referenceHosts);
    if (!perf::writeReport(options.report, host, calibrated, benchmarks, sampled))
        return 1;
    bool failed = false;
    for (const auto &r : sampled) {
        print(r);
        failed = failed || r.failures > 0;
    }
    for (const auto &r : benchmarks)
        print(r);
    std::cout << (calibrated ? "calibrated host\n" : "uncalibrated host: observations only\n");
    return failed || overlayFailed ? 1 : 0;
}
