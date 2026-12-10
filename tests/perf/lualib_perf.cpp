#include "perf_harness.h"

#include "hikari/application/automation.h"
#include "hikari/application/edit_session.h"
#include "hikari/application/macro_transaction.h"
#include "hikari/backends/lua_script_host.h"
#include "hikari/core/ass_load.h"

#include <QCoreApplication>
#include <QElapsedTimer>
#include <QFile>
#include <QString>
#include <QTemporaryDir>

#include <chrono>
#include <cstring>
#include <functional>
#include <iostream>
#include <optional>
#include <string>
#include <vector>

using namespace hikari;
using hikari::application::DialogRequest;
using hikari::application::HostService;
using hikari::application::HostServiceReply;
using hikari::application::HostServiceRequest;
using hikari::backends::LuaScriptHost;

namespace {

using Clock = std::chrono::steady_clock;

bool waitFor(const std::function<bool()> &done, int ms = 120'000)
{
    QElapsedTimer t;
    t.start();
    while (!done() && t.elapsed() < ms)
        QCoreApplication::processEvents(QEventLoop::AllEvents, 5);
    return done();
}

std::vector<std::byte> generateSkewAss(int lineCount, int selectedIndex)
{
    std::string s = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n"
                    "[V4+ Styles]\n"
                    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, "
                    "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, "
                    "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
                    "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,"
                    "2,10,10,10,1\n\n"
                    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    s.reserve(static_cast<std::size_t>(lineCount) * 64);
    for (int i = 0; i < lineCount; ++i) {
        if (i == selectedIndex)
            s += "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\clip(m 854 284 l 860 284 1168 447 1160 "
                 "447)\\1c&H130EE2&}Skew {\\1c&H20FFFF&}gradient {\\1c&HDAFDFF&}test\n";
        else
            s += "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,Plain line\n";
    }
    std::vector<std::byte> out(s.size());
    std::memcpy(out.data(), s.data(), s.size());
    return out;
}

int findMacro(const LuaScriptHost &host, const std::string &name)
{
    for (std::size_t i = 0; i < host.info().macros.size(); ++i)
        if (host.info().macros[i].name == name)
            return static_cast<int>(i);
    return -1;
}

std::optional<perf::BenchmarkResult> benchTaskFlood(const QString &workDir)
{
    const QString scriptPath = workDir + QStringLiteral("/task-flood.lua");
    {
        QFile f(scriptPath);
        if (!f.open(QIODevice::WriteOnly))
            return std::nullopt;
        f.write("script_name = 'Task flood'\n"
                "aegisub.register_macro('Flood', '', function()\n"
                "  for i = 1, 20000 do aegisub.progress.task('Making gradient, line (' .. i .. ' / 20000)') end\n"
                "end)\n");
    }

    LuaScriptHost host(QStringLiteral(HIKARI_LUA_HELPER), scriptPath, QStringLiteral(HIKARI_LUA_INCLUDE));
    std::size_t tasks = 0;
    std::optional<LuaScriptHost::RunOutcome> outcome;
    QObject::connect(&host, &LuaScriptHost::taskChanged, [&](const QString &) { ++tasks; });
    QObject::connect(&host, &LuaScriptHost::finished, [&](LuaScriptHost::RunOutcome o, const QString &) { outcome = o; });
    host.load();
    if (!waitFor([&] { return host.state() != LuaScriptHost::State::Loading; }) ||
        host.state() != LuaScriptHost::State::Ready)
        return std::nullopt;

    const int index = findMacro(host, "Flood");
    if (index < 0)
        return std::nullopt;

    auto runOnce = [&]() -> std::optional<double> {
        tasks = 0;
        outcome.reset();
        const auto start = Clock::now();
        if (!host.run(index) || !waitFor([&] { return outcome.has_value(); }))
            return std::nullopt;
        const double us = std::chrono::duration<double, std::micro>(Clock::now() - start).count();
        if (*outcome != LuaScriptHost::RunOutcome::Ok)
            return std::nullopt;
        return us;
    };

    if (!runOnce())
        return std::nullopt;

    std::vector<double> samples;
    std::size_t lastTasks = 0;
    for (int i = 0; i < 5; ++i) {
        const auto us = runOnce();
        if (!us)
            return std::nullopt;
        samples.push_back(*us);
        lastTasks = tasks;
    }

    perf::BenchmarkResult r;
    r.name = "lualib.progress_task_flood_20k";
    r.runs.push_back(perf::statsOf(std::move(samples)));
    r.observations["task_events"] = static_cast<double>(lastTasks);
    return r;
}

std::optional<perf::BenchmarkResult> benchSkewGradient(const QString &workDir)
{
    constexpr int kLines = 20'000;
    constexpr int kSelected = 10'000;
    application::EditSession session(core::loadAss(generateSkewAss(kLines, kSelected)).document);
    const auto lines = session.document().lines();
    if (static_cast<int>(lines.size()) != kLines)
        return std::nullopt;
    const auto selectedId = lines[kSelected]->id;
    session.setSelection(application::Selection{selectedId, {selectedId}});
    const auto snapshot = application::snapshotForMacro(session);
    if (!snapshot)
        return std::nullopt;

    const std::string userDir = workDir.toStdString();
    LuaScriptHost host(QStringLiteral(HIKARI_LUA_HELPER), QStringLiteral(HIKARI_AUTOLOAD_DIR "/skew gradient.lua"),
                       QStringLiteral(HIKARI_LUA_INCLUDE));
    host.setServiceHandler([userDir](const HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
        if (r.service == HostService::DecodePath) {
            HostServiceReply out;
            out.strings = {userDir};
            reply(out);
            return;
        }
        if (r.service == HostService::TextExtents) {
            HostServiceReply out;
            out.numbers = {static_cast<double>(r.strings.at(0).size()) * 24.0, 48.0, 10.0, 0.0};
            reply(out);
            return;
        }
        reply(HostServiceReply::unavailable());
    });
    host.setDialogHandler([](const DialogRequest &request, LuaScriptHost::DialogReply reply) {
        auto result = application::initialDialogResult(request);
        result.pressed = 0;
        reply(result);
    });

    std::size_t tasks = 0;
    std::optional<LuaScriptHost::RunOutcome> outcome;
    QObject::connect(&host, &LuaScriptHost::taskChanged, [&](const QString &) { ++tasks; });
    QObject::connect(&host, &LuaScriptHost::finished, [&](LuaScriptHost::RunOutcome o, const QString &) { outcome = o; });
    host.load();
    if (!waitFor([&] { return host.state() != LuaScriptHost::State::Loading; }) ||
        host.state() != LuaScriptHost::State::Ready)
        return std::nullopt;

    const int index = findMacro(host, "Skew gradient");
    if (index < 0)
        return std::nullopt;

    auto runOnce = [&]() -> std::optional<double> {
        tasks = 0;
        outcome.reset();
        const auto start = Clock::now();
        if (!host.run(index, *snapshot) || !waitFor([&] { return outcome.has_value(); }))
            return std::nullopt;
        const double us = std::chrono::duration<double, std::micro>(Clock::now() - start).count();
        if (*outcome != LuaScriptHost::RunOutcome::Ok || !host.lastResult())
            return std::nullopt;
        return us;
    };

    if (!runOnce())
        return std::nullopt;

    std::vector<double> samples;
    std::size_t lastTasks = 0;
    std::size_t outputLines = 0;
    for (int i = 0; i < 5; ++i) {
        const auto us = runOnce();
        if (!us)
            return std::nullopt;
        samples.push_back(*us);
        lastTasks = tasks;
        outputLines = host.lastResult()->dialogues.size();
    }

    perf::BenchmarkResult r;
    r.name = "lualib.skew_gradient_20k";
    r.runs.push_back(perf::statsOf(std::move(samples)));
    r.observations["task_events"] = static_cast<double>(lastTasks);
    r.observations["output_lines"] = static_cast<double>(outputLines);
    return r;
}

}

int main(int argc, char **argv)
{
    if (argc < 3) {
        std::cerr << "usage: hikari_lualib_perf <report.json> <reference-hosts.json>\n";
        return 2;
    }
    QCoreApplication app(argc, argv);
    QTemporaryDir dir;
    if (!dir.isValid())
        return 1;

    std::vector<perf::BenchmarkResult> results;
    for (auto fn : {benchTaskFlood, benchSkewGradient}) {
        auto r = fn(dir.path());
        if (!r)
            return 1;
        std::cout << r->name << " p50=" << (r->runs[0].p50Us / 1000.0) << " ms"
                  << " p95=" << (r->runs[0].p95Us / 1000.0) << " ms";
        for (const auto &[k, v] : r->observations)
            std::cout << ' ' << k << '=' << v;
        std::cout << '\n';
        results.push_back(std::move(*r));
    }

    const auto host = perf::currentHost();
    return perf::writeReport(argv[1], host, perf::isCalibrated(host, argv[2]), results) ? 0 : 1;
}
