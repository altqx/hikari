#include "perf_harness.h"

#include "hikari/application/automation.h"
#include "hikari/application/automation_services.h"
#include "hikari/application/edit_session.h"
#include "hikari/application/macro_transaction.h"
#include "hikari/backends/lua_script_host.h"
#include "hikari/core/ass_load.h"

#include <QCoreApplication>
#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QString>
#include <QTemporaryDir>

#include <chrono>
#include <cstring>
#include <functional>
#include <iostream>
#include <optional>
#include <set>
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

std::vector<std::byte> generateAssfAss(int lineCount, bool withTags)
{
    std::string s = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n"
                    "[V4+ Styles]\n"
                    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, "
                    "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, "
                    "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
                    "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,"
                    "2,10,10,10,1\n\n"
                    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    constexpr std::string_view kTagged =
        "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\an5\\pos(960,540)\\fnArial\\fs48\\fscx105\\fscy95"
        "\\fsp1.5\\frz-12.5\\frx3\\fry-2\\fax0.1\\bord2.5\\shad1.5\\blur1.2\\1c&H112233&\\3c&H445566&\\alpha&H10&"
        "\\fad(100,150)\\clip(10,20,300,400)\\t(0,250,\\fs52)}Sign text\n";
    constexpr std::string_view kPlain =
        "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,Plain dialogue text without override tags\n";
    const std::string_view row = withTags ? kTagged : kPlain;
    s.reserve(s.size() + static_cast<std::size_t>(lineCount) * row.size());
    for (int i = 0; i < lineCount; ++i)
        s.append(row);
    std::vector<std::byte> out(s.size());
    std::memcpy(out.data(), s.data(), s.size());
    return out;
}

std::optional<perf::BenchmarkResult> benchAssfParse(const QString &workDir, bool withTags)
{
    constexpr int kLines = 5'000;
    const QString automation = workDir + QStringLiteral("/Automation");
    for (const char *sub : {"config", "log", "autosave", "temp"})
        QDir().mkpath(automation + QLatin1Char('/') + QLatin1String(sub));
    {
        QFile cfg(automation + QStringLiteral("/config/l0.DependencyControl.json"));
        if (!cfg.open(QIODevice::WriteOnly))
            return std::nullopt;
        cfg.write(R"({"config": {"updaterEnabled": false}})");
    }
    const QString scriptPath = workDir + QStringLiteral("/assf-parse.lua");
    {
        QFile f(scriptPath);
        if (!f.open(QIODevice::WriteOnly))
            return std::nullopt;
        f.write("script_name = 'ASSF parse bench'\n"
                "local LineCollection = require('a-mo.LineCollection')\n"
                "local ASS = require('l0.ASSFoundation')\n"
                "aegisub.register_macro('Parse', '', function(subs, sel)\n"
                "  local parsed = 0\n"
                "  LineCollection(subs, sel):runCallback(function(_, line)\n"
                "    ASS:parse(line)\n"
                "    parsed = parsed + 1\n"
                "  end)\n"
                "  aegisub.log('%d', parsed)\n"
                "end)\n");
    }

    application::EditSession session(core::loadAss(generateAssfAss(kLines, withTags)).document);
    std::set<core::LineId> all;
    for (const auto *line : session.document().lines())
        all.insert(line->id);
    session.setSelection(application::Selection{*all.begin(), all});
    const auto snapshot = application::snapshotForMacro(session);
    if (!snapshot)
        return std::nullopt;

    application::AutomationPathContext paths;
    paths.automationDir = automation.toStdString();
#ifdef _WIN32
    paths.windows = true;
#endif
    LuaScriptHost host(QStringLiteral(HIKARI_LUA_HELPER), scriptPath, QStringLiteral(HIKARI_LUA_INCLUDE));
    host.setServiceHandler([paths](const HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
        if (r.service != HostService::DecodePath)
            return reply(HostServiceReply::unavailable());
        HostServiceReply out;
        out.strings = {application::decodeAutomationPath(r.strings.at(0), paths)};
        reply(out);
    });
    std::optional<LuaScriptHost::RunOutcome> outcome;
    QObject::connect(&host, &LuaScriptHost::finished, [&](LuaScriptHost::RunOutcome o, const QString &) { outcome = o; });
    host.load();
    if (!waitFor([&] { return host.state() != LuaScriptHost::State::Loading; }) ||
        host.state() != LuaScriptHost::State::Ready)
        return std::nullopt;

    const int index = findMacro(host, "Parse");
    if (index < 0)
        return std::nullopt;

    auto runOnce = [&]() -> std::optional<double> {
        outcome.reset();
        const auto start = Clock::now();
        if (!host.run(index, *snapshot) || !waitFor([&] { return outcome.has_value(); }))
            return std::nullopt;
        const double us = std::chrono::duration<double, std::micro>(Clock::now() - start).count();
        if (*outcome != LuaScriptHost::RunOutcome::Ok)
            return std::nullopt;
        return us;
    };

    if (!runOnce())
        return std::nullopt;

    std::vector<double> samples;
    for (int i = 0; i < 5; ++i) {
        const auto us = runOnce();
        if (!us)
            return std::nullopt;
        samples.push_back(*us);
    }

    perf::BenchmarkResult r;
    r.name = withTags ? "lualib.assf_parse_5k" : "lualib.assf_parse_plain_5k";
    r.runs.push_back(perf::statsOf(std::move(samples)));
    r.observations["lines"] = kLines;
    r.observations["tags_per_line"] = withTags ? 20 : 0;
    return r;
}

std::optional<perf::BenchmarkResult> benchAssfParseTagged(const QString &workDir)
{
    return benchAssfParse(workDir, true);
}

std::optional<perf::BenchmarkResult> benchAssfParsePlain(const QString &workDir)
{
    return benchAssfParse(workDir, false);
}

std::optional<perf::BenchmarkResult> benchAssfEffectiveTags(const QString &workDir)
{
    constexpr int kLines = 500;
    constexpr int kTagSections = 20;
    const QString automation = workDir + QStringLiteral("/Automation");
    for (const char *sub : {"config", "log", "autosave", "temp"})
        QDir().mkpath(automation + QLatin1Char('/') + QLatin1String(sub));
    {
        QFile cfg(automation + QStringLiteral("/config/l0.DependencyControl.json"));
        if (!cfg.open(QIODevice::WriteOnly))
            return std::nullopt;
        cfg.write(R"({"config": {"updaterEnabled": false}})");
    }
    const QString scriptPath = workDir + QStringLiteral("/assf-eff-tags-bench.lua");
    {
        QFile f(scriptPath);
        if (!f.open(QIODevice::WriteOnly))
            return std::nullopt;
        f.write("script_name = 'ASSF effective tags bench'\n"
                "local LineCollection = require('a-mo.LineCollection')\n"
                "local ASS = require('l0.ASSFoundation')\n"
                "aegisub.register_macro('EffTags', '', function(subs, sel)\n"
                "  local totalW = 0\n"
                "  LineCollection(subs, sel):runCallback(function(_, line)\n"
                "    local data = ASS:parse(line)\n"
                "    local w = data:getTextExtents()\n"
                "    data:getDefaultTags()\n"
                "    totalW = totalW + w\n"
                "  end)\n"
                "  aegisub.log('%g', totalW)\n"
                "end)\n");
    }

    std::string ass = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n"
                      "[V4+ Styles]\n"
                      "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, "
                      "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, "
                      "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
                      "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,"
                      "2,10,10,10,1\n\n"
                      "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    std::string row = "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,";
    for (int s = 0; s < kTagSections; ++s)
        row += "{\\fs" + std::to_string(24 + s) + "\\bord" + std::to_string(1 + (s % 4)) + "}t" + std::to_string(s);
    row += '\n';
    ass.reserve(ass.size() + static_cast<std::size_t>(kLines) * row.size());
    for (int i = 0; i < kLines; ++i)
        ass.append(row);
    std::vector<std::byte> bytes(ass.size());
    std::memcpy(bytes.data(), ass.data(), ass.size());

    application::EditSession session(core::loadAss(bytes).document);
    std::set<core::LineId> all;
    for (const auto *line : session.document().lines())
        all.insert(line->id);
    session.setSelection(application::Selection{*all.begin(), all});
    const auto snapshot = application::snapshotForMacro(session);
    if (!snapshot)
        return std::nullopt;

    application::AutomationPathContext paths;
    paths.automationDir = automation.toStdString();
#ifdef _WIN32
    paths.windows = true;
#endif
    LuaScriptHost host(QStringLiteral(HIKARI_LUA_HELPER), scriptPath, QStringLiteral(HIKARI_LUA_INCLUDE));
    host.setServiceHandler([paths](const HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
        if (r.service == HostService::DecodePath) {
            HostServiceReply out;
            out.strings = {application::decodeAutomationPath(r.strings.at(0), paths)};
            reply(out);
            return;
        }
        if (r.service == HostService::TextExtents) {
            HostServiceReply out;
            out.numbers = {static_cast<double>(r.strings.at(0).size()) * 20.0, 48.0, 10.0, 0.0};
            reply(out);
            return;
        }
        reply(HostServiceReply::unavailable());
    });
    std::optional<LuaScriptHost::RunOutcome> outcome;
    QObject::connect(&host, &LuaScriptHost::finished, [&](LuaScriptHost::RunOutcome o, const QString &) { outcome = o; });
    host.load();
    if (!waitFor([&] { return host.state() != LuaScriptHost::State::Loading; }) ||
        host.state() != LuaScriptHost::State::Ready)
        return std::nullopt;

    const int index = findMacro(host, "EffTags");
    if (index < 0)
        return std::nullopt;

    auto runOnce = [&]() -> std::optional<double> {
        outcome.reset();
        const auto start = Clock::now();
        if (!host.run(index, *snapshot) || !waitFor([&] { return outcome.has_value(); }))
            return std::nullopt;
        const double us = std::chrono::duration<double, std::micro>(Clock::now() - start).count();
        if (*outcome != LuaScriptHost::RunOutcome::Ok)
            return std::nullopt;
        return us;
    };

    if (!runOnce())
        return std::nullopt;

    std::vector<double> samples;
    for (int i = 0; i < 5; ++i) {
        const auto us = runOnce();
        if (!us)
            return std::nullopt;
        samples.push_back(*us);
    }

    perf::BenchmarkResult r;
    r.name = "lualib.assf_effective_tags";
    r.runs.push_back(perf::statsOf(std::move(samples)));
    r.observations["lines"] = kLines;
    r.observations["tag_sections"] = kTagSections;
    return r;
}

std::optional<perf::BenchmarkResult> benchReSub50k(const QString &workDir)
{
    constexpr int kCalls = 50'000;
    const QString scriptPath = workDir + QStringLiteral("/re-sub-50k.lua");
    {
        QFile f(scriptPath);
        if (!f.open(QIODevice::WriteOnly))
            return std::nullopt;
        f.write("script_name = 're.sub 50k bench'\n"
                "local re = require('aegisub.re')\n"
                "aegisub.register_macro('ReSub', '', function()\n"
                "  local line = '{\\\\an5\\\\fs48\\\\bord2}Sample subtitle line text'\n"
                "  local changed = 0\n"
                "  for i = 1, 50000 do\n"
                "    local out = re.sub(line, '\\\\\\\\fs\\\\d+', '')\n"
                "    if #out < #line then changed = changed + 1 end\n"
                "  end\n"
                "  aegisub.log('%d', changed)\n"
                "end)\n");
    }

    LuaScriptHost host(QStringLiteral(HIKARI_LUA_HELPER), scriptPath, QStringLiteral(HIKARI_LUA_INCLUDE));
    std::optional<LuaScriptHost::RunOutcome> outcome;
    QObject::connect(&host, &LuaScriptHost::finished, [&](LuaScriptHost::RunOutcome o, const QString &) { outcome = o; });
    host.load();
    if (!waitFor([&] { return host.state() != LuaScriptHost::State::Loading; }) ||
        host.state() != LuaScriptHost::State::Ready)
        return std::nullopt;

    const int index = findMacro(host, "ReSub");
    if (index < 0)
        return std::nullopt;

    auto runOnce = [&]() -> std::optional<double> {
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
    for (int i = 0; i < 5; ++i) {
        const auto us = runOnce();
        if (!us)
            return std::nullopt;
        samples.push_back(*us);
    }

    perf::BenchmarkResult r;
    r.name = "lualib.re_sub_50k";
    r.runs.push_back(perf::statsOf(std::move(samples)));
    r.observations["calls"] = kCalls;
    return r;
}

std::optional<perf::BenchmarkResult> benchBezier60Char(const QString &workDir)
{
    (void)workDir;
    const std::string ass =
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n"
        "[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, "
        "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, "
        "MarginR, MarginV, Encoding\n"
        "Style: Default,Arial,32,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,2,20,20,20,1\n\n"
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
        "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\clip(m 50 900 b 200 100 1700 100 1850 900)}"
        "The quick brown fox jumps over the lazy dog near the river!!\n";
    std::vector<std::byte> bytes(ass.size());
    std::memcpy(bytes.data(), ass.data(), ass.size());

    application::EditSession session(core::loadAss(bytes).document);
    const auto lines = session.document().lines();
    if (lines.empty())
        return std::nullopt;
    const auto id = lines.front()->id;
    session.setSelection(application::Selection{id, {id}});
    const auto snapshot = application::snapshotForMacro(session);
    if (!snapshot)
        return std::nullopt;

    LuaScriptHost host(QStringLiteral(HIKARI_LUA_HELPER), QStringLiteral(HIKARI_AUTOLOAD_DIR "/BezierToText.lua"),
                       QStringLiteral(HIKARI_LUA_INCLUDE));
    host.setServiceHandler([](const HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
        if (r.service == HostService::TextExtents) {
            HostServiceReply out;
            out.numbers = {static_cast<double>(r.strings.at(0).size()) * 17.6, 32.0, 6.72, 0.0};
            reply(out);
            return;
        }
        reply(HostServiceReply::unavailable());
    });
    std::optional<LuaScriptHost::RunOutcome> outcome;
    QObject::connect(&host, &LuaScriptHost::finished, [&](LuaScriptHost::RunOutcome o, const QString &) { outcome = o; });
    host.load();
    if (!waitFor([&] { return host.state() != LuaScriptHost::State::Loading; }) ||
        host.state() != LuaScriptHost::State::Ready)
        return std::nullopt;

    const int index = findMacro(host, "Bezier");
    if (index < 0)
        return std::nullopt;

    auto runOnce = [&]() -> std::optional<double> {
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
    std::size_t outputLines = 0;
    for (int i = 0; i < 5; ++i) {
        const auto us = runOnce();
        if (!us)
            return std::nullopt;
        samples.push_back(*us);
        outputLines = host.lastResult()->dialogues.size();
    }

    perf::BenchmarkResult r;
    r.name = "lualib.bezier_60char";
    r.runs.push_back(perf::statsOf(std::move(samples)));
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
    for (auto fn : {benchTaskFlood, benchSkewGradient, benchAssfParseTagged, benchAssfParsePlain,
                    benchAssfEffectiveTags, benchReSub50k, benchBezier60Char}) {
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
