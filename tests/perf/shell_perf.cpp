#include "generated_scripts.h"
#include "perf_harness.h"

#include "docking.h"
#include "freed_memory.h"
#include "line_editor_controller.h"
#include "line_grid.h"
#include "theme.h"
#include "hikari/app/application.h"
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

#if defined(__GLIBC__)
#include <malloc.h>
#endif

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdint>
#include <functional>
#include <iostream>
#include <memory>
#include <mutex>
#include <stdexcept>
#include <string>
#include <string_view>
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
    std::string report, referenceHosts, work, video, only;
    int memoryCycles = 30;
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
        else if (a == QLatin1String("--memory-cycles"))
            options.memoryCycles = std::stoi(next());
        else if (a == QLatin1String("--only"))
            options.only = next();
        else
            positional.push_back(a.toStdString());
    }
    if (positional.size() != 2 || options.work.empty()) {
        std::cerr << "usage: hikari_perf_shell <report.json> <reference-hosts.json> --work <dir> [--video <file>]"
                     " [--memory-cycles N] [--only open|editor|live|memory]\n";
        return 2;
    }
    options.report = positional[0];
    options.referenceHosts = positional[1];
    ui::theme::chooseControlsStyle();
    std::vector<perf::BenchmarkResult> benchmarks;
    std::vector<perf::FreshResult> sampled;
    const auto wants = [&options](std::string_view part) { return options.only.empty() || options.only == part; };
    try {
        if (wants("open")) {
            Shell shell(QString::fromStdString(options.work + "/open"));
            for (const int lines : {1'000, 10'000, 50'000, 200'000})
                sampled.push_back(openBySize(shell, options, lines));
        }
        if (wants("editor")) {
            Shell shell(QString::fromStdString(options.work + "/editor"));
            shell.application->openFile(writeScript(options, "mixed-50000", 50'000, perf::ScriptKind::Mixed));
            showMiddleLine(shell);
            benchmarks.push_back(keystrokes(shell, "app.editor.keystroke.50k", Typing::Keys));
        }
        if (wants("live") && !options.video.empty()) {
            Shell shell(QString::fromStdString(options.work + "/live"));
            shell.application->openFile(writeScript(options, "karaoke-20000", 20'000, perf::ScriptKind::Karaoke));
            shell.application->video().openVideo(QString::fromStdString(options.video));
            if (!waitUntil([&] { return shell.application->video().hasVideo(); }))
                throw std::runtime_error("the video did not open");
            showMiddleLine(shell);
            benchmarks.push_back(keystrokes(shell, "app.live_edit.keystroke.20k", Typing::Controller));
        }
        if (wants("memory")) {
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
    return failed ? 1 : 0;
}
