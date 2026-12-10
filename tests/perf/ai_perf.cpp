#include "perf_harness.h"

#include "hikari/app/agent_controller.h"
#include "hikari/app/ai_features.h"
#include "hikari/app/api_host.h"
#include "hikari/app/application.h"
#include "hikari/app/inline_ai_controller.h"
#include "hikari/application/ai_providers.h"
#include "hikari/application/edit_session.h"
#include "hikari/backends/ai_agent_broker.h"
#include "hikari/backends/ai_agent_cli.h"
#include "hikari/backends/ai_sidecar_host.h"
#include "settings_store.h"

#include <QCoreApplication>
#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QGuiApplication>
#include <QTemporaryDir>

#if defined(__GLIBC__)
#include <malloc.h>
#endif

#include <algorithm>
#include <chrono>
#include <cstdio>
#include <iostream>
#include <memory>
#include <string>
#include <vector>

using namespace hikari;
namespace ai = application::ai;

namespace {

using Clock = std::chrono::steady_clock;

double elapsedMs(Clock::time_point start)
{
    return std::chrono::duration<double, std::milli>(Clock::now() - start).count();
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

class MemoryKeys final : public ai::KeyStore {
public:
    void read(const std::string &, std::function<void(ai::KeyResult)> done) override { done(ai::KeyResult("key")); }
    void write(const std::string &, const std::string &, std::function<void(std::optional<ai::KeyError>)> done) override
    {
        done(std::nullopt);
    }
    void remove(const std::string &, std::function<void(std::optional<ai::KeyError>)> done) override
    {
        done(std::nullopt);
    }
};

class MemoryConfigs final : public ai::ConfigStore {
public:
    explicit MemoryConfigs(ai::Config config) : m_config(std::move(config)) {}
    ai::Config load() override { return m_config; }
    bool save(const ai::Config &config) override
    {
        m_config = config;
        return true;
    }

private:
    ai::Config m_config;
};

QByteArray makeAssScript(int lines)
{
    QByteArray out = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n"
                     "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    out.reserve(static_cast<qsizetype>(lines) * 96);
    char buf[256];
    for (int i = 0; i < lines; ++i) {
        const int ms = i * 1000;
        const int sH = ms / 3600000, sM = (ms / 60000) % 60, sS = (ms / 1000) % 60;
        const int e = ms + 900;
        const int eH = e / 3600000, eM = (e / 60000) % 60, eS = (e / 1000) % 60;
        const int n = std::snprintf(buf, sizeof buf,
                                    "Dialogue: 0,%d:%02d:%02d.00,%d:%02d:%02d.90,Default,,0,0,0,,{\\i1}Line %d{\\i0} sample text\n",
                                    sH, sM, sS, eH, eM, eS, i);
        out.append(buf, n);
    }
    return out;
}

perf::BenchmarkResult benchTranslate(std::string name, int lineCount, int iterations)
{
    QTemporaryDir dir;
    if (!dir.isValid())
        std::abort();
    const QString bundle = dir.filePath(QStringLiteral("local-bundle"));
    {
        QFile f(bundle);
        if (!f.open(QIODevice::WriteOnly | QIODevice::Truncate))
            std::abort();
        f.write("--mode ok");
    }
    const QString scriptPath = dir.filePath(QStringLiteral("episode.ass"));
    {
        QFile f(scriptPath);
        if (!f.open(QIODevice::WriteOnly | QIODevice::Truncate))
            std::abort();
        f.write(makeAssScript(lineCount));
    }

    ai::Config config;
    ai::Provider provider = ai::presetProvider(ai::Preset::OpenRouter, "or", "OpenRouter");
    provider.models = {{.id = "inline-upper", .name = "Upper", .price = ai::Price{.input = 0.5, .output = 0.0}}};
    config.providers.push_back(provider);
    config.roles[ai::Role::Chat] = {"or", "inline-upper"};
    config.roles[ai::Role::Translator] = {"or", "inline-upper"};
    config.roles[ai::Role::Reviewer] = {"or", "inline-upper"};

    app::Application *appPtr = nullptr;
    app::AiFeatures::Ports ports;
    ports.keyStore = [] { return std::make_unique<MemoryKeys>(); };
    ports.configStore = [config] { return std::make_unique<MemoryConfigs>(config); };
    ports.sidecarHost = [&dir, &appPtr](const backends::ai::SidecarInstall &install) {
        backends::ai::AiSidecarHost::Options o;
        o.program = QStringLiteral(HIKARI_FAKE_AI_SIDECAR);
        o.arguments = {install.bundle};
        o.workingDirectory = dir.filePath(QStringLiteral("ai/work"));
        o.handshakeMs = 10'000;
        return std::make_unique<backends::ai::AiSidecarHost>(std::move(o), &appPtr->apiHost()->api(),
                                                             api::Caller{.id = "ai", .label = "AI", .reviewed = true});
    };
    ports.localSidecar = backends::ai::SidecarInstall{QStringLiteral("0.0.0-dev"), {}, bundle, {}};
    ports.agents = [](backends::ai::AgentBroker &, application::ai::KeyStore &) {};
    ports.agentOnPath = [](const QString &) { return false; };

    app::Application::Options options;
    options.settingsFile = dir.filePath(QStringLiteral("settings.toml"));
    options.userFolder = dir.filePath(QStringLiteral("user"));
    options.playbackAudio = false;
    options.aiPorts = std::move(ports);
    app::Application application(options);
    appPtr = &application;
    application.settingsStore()->set(app::AgentController::kModeSetting, QStringLiteral("auto"));

    if (!application.openFile(scriptPath))
        std::abort();
    QMetaObject::invokeMethod(&application, "selectAllLines");

    auto &inlineAi = *application.inlineAi();
    const QVariantMap ask{{QStringLiteral("action"), QStringLiteral("translate")},
                          {QStringLiteral("language"), QStringLiteral("French")}};

    const double heapBefore = heapMiB();
    std::vector<double> totalSamplesUs;
    double longestGuiStallMs = 0.0;
    double lastPlanMs = 0.0;
    int lastRunChanged = 0;

    for (int iter = 0; iter < iterations; ++iter) {
        if (iter > 0) {
            if (auto target = application.workspace().editingTarget())
                if (auto *session = application.files().session(*target))
                    session->undo();
            QMetaObject::invokeMethod(&application, "selectAllLines");
        }
        int runChangedCount = 0;
        bool finished = false;
        const auto c1 = QObject::connect(&inlineAi, &app::InlineAiController::runChanged,
                                         [&] { ++runChangedCount; });
        const auto c2 = QObject::connect(&inlineAi, &app::InlineAiController::finished,
                                         [&](const QString &) { finished = true; });

        const auto planStart = Clock::now();
        const QVariantMap planned = inlineAi.plan(ask, false);
        lastPlanMs = elapsedMs(planStart);
        if (planned.value(QStringLiteral("send")).toInt() != lineCount)
            std::abort();

        const auto runStart = Clock::now();
        const auto startSlice = Clock::now();
        if (!inlineAi.start(ask, false))
            std::abort();
        longestGuiStallMs = std::max(longestGuiStallMs, elapsedMs(startSlice));

        QElapsedTimer guard;
        guard.start();
        while (!finished || inlineAi.progress().value(QStringLiteral("running")).toBool()) {
            const auto sliceStart = Clock::now();
            QCoreApplication::processEvents(QEventLoop::AllEvents, 5);
            const double sliceMs = elapsedMs(sliceStart);
            longestGuiStallMs = std::max(longestGuiStallMs, sliceMs);
            if (guard.elapsed() > 180'000)
                std::abort();
        }
        totalSamplesUs.push_back(elapsedMs(runStart) * 1000.0);
        lastRunChanged = runChangedCount;

        QObject::disconnect(c1);
        QObject::disconnect(c2);
    }

    perf::BenchmarkResult result{std::move(name), std::chrono::milliseconds(0),
                                 {perf::statsOf(totalSamplesUs)}, 0.0, {}};
    result.observations["totalMs"] = result.runs.front().p50Us / 1000.0;
    result.observations["planMs"] = lastPlanMs;
    result.observations["longestGuiStallMs"] = longestGuiStallMs;
    result.observations["runChangedSignals"] = static_cast<double>(lastRunChanged);
    if (heapBefore >= 0.0)
        result.observations["heapDeltaMiB"] = heapMiB() - heapBefore;
    return result;
}

perf::BenchmarkResult benchAgentDiscovery(std::string name, int chunks)
{
    QTemporaryDir dir;
    if (!dir.isValid())
        std::abort();
    QStringList fakePathDirs;
    for (int i = 0; i < 20; ++i) {
        const QString sub = dir.filePath(QStringLiteral("path/%1").arg(i));
        QDir().mkpath(sub);
        fakePathDirs << sub;
    }
    const QString bin = dir.filePath(QStringLiteral("path/19"));
#ifdef Q_OS_WIN
    const QString agy = bin + QStringLiteral("/agy.cmd");
#else
    const QString agy = bin + QStringLiteral("/agy");
#endif
    {
        QFile f(agy);
        if (!f.open(QIODevice::WriteOnly | QIODevice::Truncate))
            std::abort();
        f.write("#!/bin/sh\n");
        f.setPermissions(f.permissions() | QFile::ExeOwner);
    }

    int pathScans = 0;
    app::AiFeatures::Ports ports;
    ports.keyStore = [] { return std::make_unique<MemoryKeys>(); };
    ports.configStore = [] { return std::make_unique<MemoryConfigs>(ai::Config{}); };
    ports.agents = [](backends::ai::AgentBroker &, application::ai::KeyStore &) {};
    ports.agentOnPath = [&](const QString &agent) {
        ++pathScans;
        return !backends::ai::findAgentCli(agent, fakePathDirs).isEmpty();
    };
    ports.acpCli = [&](const QString &command) {
        ++pathScans;
        return backends::ai::findAgentCli(command, fakePathDirs);
    };
    ports.filesConfined = [] { return true; };

    app::Application::Options options;
    options.settingsFile = dir.filePath(QStringLiteral("settings.toml"));
    options.userFolder = dir.filePath(QStringLiteral("user"));
    options.playbackAudio = false;
    options.aiPorts = std::move(ports);
    app::Application application(options);

    auto &agent = *application.agent();
    (void)agent.ready();
    (void)agent.models();
    pathScans = 0;

    std::vector<double> chunkSamplesUs;
    chunkSamplesUs.reserve(static_cast<std::size_t>(chunks));
    const auto totalStart = Clock::now();
    for (int i = 0; i < chunks; ++i) {
        const auto start = Clock::now();
        (void)agent.ready();
        (void)agent.defaultModel();
        (void)agent.defaultModelText();
        (void)agent.models();
        (void)agent.agents();
        (void)agent.thread();
        chunkSamplesUs.push_back(std::chrono::duration<double, std::micro>(Clock::now() - start).count());
    }
    const double totalMs = elapsedMs(totalStart);

    const auto churnStart = Clock::now();
    for (int i = 0; i < 20; ++i) {
        application.settingsStore()->set(app::AiFeatures::kCachingSetting, (i % 2) == 0);
        (void)agent.ready();
        (void)agent.models();
    }
    const double settingsChurnMs = elapsedMs(churnStart);

    perf::BenchmarkResult result{std::move(name), std::chrono::milliseconds(0),
                                 {perf::statsOf(chunkSamplesUs)}, 0.0, {}};
    result.observations["totalMs"] = totalMs;
    result.observations["usPerChunk"] = result.runs.front().p50Us;
    result.observations["settingsChurnMs"] = settingsChurnMs;
    result.observations["pathScans"] = static_cast<double>(pathScans);
    return result;
}

}

int main(int argc, char **argv)
{
    QGuiApplication qapp(argc, argv);
    std::vector<std::string> args(argv + 1, argv + argc);
    const auto pass = perf::takePassOptions(args);
    if (!pass || args.size() != 2) {
        std::cerr << "usage: hikari_ai_perf [--only NAME] [--heap-pass] <report.json> <reference-hosts.json>\n";
        return 2;
    }

    std::vector<perf::BenchmarkResult> results;
    const int iters = pass->heapPass ? 1 : 3;
    if (pass->wants("ai.inline.translate_2k"))
        results.push_back(benchTranslate("ai.inline.translate_2k", 2'000, iters));
    if (pass->wants("ai.inline.translate_5k"))
        results.push_back(benchTranslate("ai.inline.translate_5k", 5'000, iters));
    if (pass->wants("ai.inline.translate_50k"))
        results.push_back(benchTranslate("ai.inline.translate_50k", 50'000, 1));
    if (pass->wants("ai.agent.stream_1k_chunks"))
        results.push_back(benchAgentDiscovery("ai.agent.stream_1k_chunks", 1'000));

    const auto host = perf::currentHost();
    const bool calibrated = perf::isCalibrated(host, args[1]);
    if (!perf::writeReport(args[0], host, calibrated, results))
        return 1;
    for (const auto &r : results) {
        std::cout << r.name << ": p50/p95 (us):";
        for (const auto &s : r.runs)
            std::cout << ' ' << s.p50Us << '/' << s.p95Us;
        for (const auto &[key, value] : r.observations)
            std::cout << "  " << key << " " << value;
        std::cout << "\n";
    }
    std::cout << (calibrated ? "calibrated host\n" : "uncalibrated host: observations only\n");
    return 0;
}
