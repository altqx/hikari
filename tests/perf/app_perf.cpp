#include "fresh_run.h"
#include "perf_harness.h"

#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QString>

#include <cstdlib>
#include <iostream>
#include <string>
#include <vector>

using namespace hikari;

namespace {

struct Options {
    std::string report, referenceHosts, app, work;
    int samples = perf::kMinimumFreshSamples;
    int quitSamples = perf::kMinimumFreshSamples;
    bool dropCaches = false;
};

const std::vector<std::pair<std::string, std::string>> kStartupSpans{
    {perf::kSpawnEvent, "first_frame"},
    {"process_start", "first_frame"},
    {"qguiapp_ready", "window_complete"},
    {"window_complete", "first_frame"},
};

std::string fresh(const std::string &path)
{
    QDir(QString::fromStdString(path)).removeRecursively();
    QDir().mkpath(QString::fromStdString(path));
    return path;
}

enum class Runtime { Linked, Unreachable };

std::vector<std::pair<std::string, std::string>> userFolderEnvironment(const std::string &root,
                                                                       Runtime runtime = Runtime::Linked)
{
    std::vector<std::pair<std::string, std::string>> environment{
        {"HIKARISUB_USER_DIR", root + "/user"},
        {"XDG_CACHE_HOME", root + "/cache"},
        {"HIKARISUB_PERF_QUIT_AFTER", "memory.first_frame"},
    };
#ifdef _WIN32
    environment.emplace_back("LOCALAPPDATA", root + "/local");
#else
    // The single-instance socket lives in XDG_RUNTIME_DIR. A private one that links everything else (Wayland,
    // PipeWire, Pulse, the session bus) keeps a running HikariSub from taking the launch.
    const std::string ownRuntime = root + "/runtime";
    QDir().mkpath(QString::fromStdString(ownRuntime));
    QFile::setPermissions(QString::fromStdString(ownRuntime),
                          QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner);
    if (const QString real = qEnvironmentVariable("XDG_RUNTIME_DIR"); runtime == Runtime::Linked && !real.isEmpty()) {
        const QDir realDir(real);
        for (const QString &entry :
             realDir.entryList(QDir::AllEntries | QDir::Hidden | QDir::System | QDir::NoDotAndDotDot)) {
            if (entry.startsWith(QLatin1String("io.github.altqx.HikariSub")))
                continue;
            QFile::link(realDir.filePath(entry), QString::fromStdString(ownRuntime) + QLatin1Char('/') + entry);
        }
    }
    environment.emplace_back("XDG_RUNTIME_DIR", ownRuntime);
#endif
    return environment;
}

void dropPageCache()
{
#ifdef __linux__
    if (std::system("sync && echo 3 | sudo -n tee /proc/sys/vm/drop_caches >/dev/null") != 0)
        std::cerr << "--drop-caches: sudo -n could not drop the page cache\n";
#endif
}

perf::FreshResult startupWithNewUserFolders(const Options &options)
{
    perf::FreshSpec spec;
    spec.name = options.dropCaches ? "app.startup.cold" : "app.startup.new_user_folder";
    spec.samples = options.samples;
    spec.spans = kStartupSpans;
    spec.memoryEvent = "first_frame";
    spec.traceFolder = options.work + "/traces";
    spec.command = [&options, name = spec.name](int sample) {
        const std::string root = fresh(options.work + "/" + name + "/" + std::to_string(sample));
        if (options.dropCaches)
            dropPageCache();
        return perf::FreshCommand{options.app, {}, userFolderEnvironment(root)};
    };
    return perf::runFresh(spec);
}

perf::FreshResult warmStartup(const Options &options)
{
    perf::FreshSpec spec;
    spec.name = "app.startup.warm";
    spec.samples = options.samples;
    spec.spans = kStartupSpans;
    spec.memoryEvent = "first_frame";
    spec.traceFolder = options.work + "/traces";
    spec.primingRuns = 1;
    const std::string root = fresh(options.work + "/" + spec.name);
    spec.command = [&options, root](int) { return perf::FreshCommand{options.app, {}, userFolderEnvironment(root)}; };
    return perf::runFresh(spec);
}

// https://github.com/altqx/hikari/issues/1717: with PipeWire unreachable the app can hang on quit.
perf::FreshResult quitWithUnreachableRuntime(const Options &options)
{
    perf::FreshSpec spec;
    spec.name = "app.quit.unreachable_runtime";
    spec.samples = options.quitSamples;
    spec.minimumSamples = 1;
    spec.spans = {{perf::kSpawnEvent, "first_frame"}};
    spec.traceFolder = options.work + "/traces";
    spec.timeout = std::chrono::seconds(20);
    spec.command = [&options, name = spec.name](int sample) {
        const std::string root = fresh(options.work + "/" + name + "/" + std::to_string(sample));
        return perf::FreshCommand{options.app, {}, userFolderEnvironment(root, Runtime::Unreachable)};
    };
    return perf::runFresh(spec);
}

void print(const perf::FreshResult &r)
{
    std::cout << r.name << ": " << r.failures << " failed";
    for (const auto &span : r.spans)
        std::cout << "\n  " << span.from << " -> " << span.to << ": p50 " << span.ms.p50 << " ms, p95 " << span.ms.p95
                  << " ms, max " << span.ms.max << " ms (" << span.ms.samples << " samples)";
    std::cout << "\n  memory at " << r.memoryEvent << ": peak RSS p50 " << r.peakResidentMiB.p50 << " MiB, private p50 "
              << r.privateMiB.p50 << " MiB\n";
}

}

int main(int argc, char **argv)
{
    QCoreApplication core(argc, argv);
    Options options;
    const QStringList arguments = QCoreApplication::arguments();
    std::vector<std::string> positional;
    for (qsizetype i = 1; i < arguments.size(); ++i) {
        const QString &a = arguments[i];
        const auto next = [&] { return i + 1 < arguments.size() ? arguments[++i].toStdString() : std::string(); };
        if (a == QLatin1String("--app"))
            options.app = next();
        else if (a == QLatin1String("--work"))
            options.work = next();
        else if (a == QLatin1String("--samples"))
            options.samples = std::stoi(next());
        else if (a == QLatin1String("--quit-samples"))
            options.quitSamples = std::stoi(next());
        else if (a == QLatin1String("--drop-caches"))
            options.dropCaches = true;
        else
            positional.push_back(a.toStdString());
    }
    if (positional.size() != 2 || options.app.empty()) {
        std::cerr << "usage: hikari_perf_app <report.json> <reference-hosts.json> --app <hikarisub> [--work <dir>]"
                     " [--samples N] [--quit-samples N] [--drop-caches]\n";
        return 2;
    }
    options.report = positional[0];
    options.referenceHosts = positional[1];
    if (options.work.empty())
        options.work = QFileInfo(QString::fromStdString(options.report)).absolutePath().toStdString() + "/perf-app";
    std::vector<perf::FreshResult> results;
    results.push_back(warmStartup(options));
    results.push_back(startupWithNewUserFolders(options));
#ifndef _WIN32
    const perf::FreshResult quit = quitWithUnreachableRuntime(options);
#endif
    const auto host = perf::currentHost();
    const bool calibrated = perf::isCalibrated(host, options.referenceHosts);
    std::vector<perf::FreshResult> reported = results;
#ifndef _WIN32
    reported.push_back(quit);
#endif
    if (!perf::writeReport(options.report, host, calibrated, {}, reported))
        return 1;
    bool failed = false;
    for (const auto &r : results) {
        print(r);
        failed = failed || r.failures > 0;
    }
#ifndef _WIN32
    std::cout << quit.name << ": " << quit.failures << " of " << options.quitSamples
              << " starts did not quit within 20 s (#1717; reported, not failed)\n";
#endif
    std::cout << (calibrated ? "calibrated host\n" : "uncalibrated host: observations only\n");
    return failed ? 1 : 0;
}
