#include "hikari/application/automation_registry.h"
#include "hikari/backends/automation_manager.h"
#include "hikari/backends/process_metrics.h"

#include <QCoreApplication>
#include <QElapsedTimer>
#include <QTemporaryDir>
#include <gtest/gtest.h>

#include <cstdio>
#include <fstream>
#include <set>

using namespace hikari;
using application::AliasProblem;
using application::AutomationRegistry;
using application::MacroIdentity;
using application::ScriptStatus;
using backends::AutomationManager;
using backends::LuaScriptHost;

namespace {

bool waitFor(const std::function<bool()> &done, int ms = 10'000)
{
    QElapsedTimer t;
    t.start();
    while (!done() && t.elapsed() < ms)
        QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
    return done();
}

std::string fixture(const char *name)
{
    return std::string(HIKARI_LUA_FIXTURES) + "/" + name;
}

void writeScript(const QString &path, const std::string &body)
{
    std::ofstream(path.toStdString()) << body;
}

struct Manager : ::testing::Test {
    static void SetUpTestSuite()
    {
        static int argc = 1;
        static char name[] = "automation_manager_tests";
        static char *argv[] = {name, nullptr};
        if (!QCoreApplication::instance())
            new QCoreApplication(argc, argv);
    }
    AutomationManager manager{QStringLiteral(HIKARI_LUA_HELPER), QStringLiteral(HIKARI_LUA_INCLUDE)};

    ScriptStatus status(const std::string &path)
    {
        for (const auto &s : manager.scripts())
            if (s.path == path)
                return s;
        return {};
    }
    bool settled(const std::string &path)
    {
        return waitFor([&] { return status(path).state != ScriptStatus::State::Loading; });
    }
};

}

TEST(AutomationRegistry, LegacyAliasesResolveOnlyWhenUnambiguous)
{
    AutomationRegistry registry;
    registry.setScript({"/a/tools.lua", "h1", {"First", "Second"}});
    registry.setScript({"/b/other.lua", "h2", {"Only"}});
    const auto ok = registry.resolve("tools.lua:1");
    ASSERT_TRUE(ok.identity);
    EXPECT_EQ(ok.identity->name, "Second");
    EXPECT_EQ(ok.identity->legacyAlias(), "tools.lua:1");
    EXPECT_EQ(registry.resolve("missing.lua:0").problem, AliasProblem::MissingScript);
    EXPECT_EQ(registry.resolve("tools.lua:2").problem, AliasProblem::OrdinalOutOfRange);
    EXPECT_EQ(registry.resolve("tools.lua").problem, AliasProblem::MalformedAlias);
    EXPECT_EQ(registry.resolve("tools.lua:x").problem, AliasProblem::MalformedAlias);

    registry.setScript({"/c/tools.lua", "h3", {"Elsewhere"}});
    const auto collision = registry.resolve("tools.lua:0");
    EXPECT_EQ(collision.problem, AliasProblem::BasenameCollision);
    EXPECT_EQ(collision.candidates.size(), 2u);
    registry.removeScript("/c/tools.lua");

    const MacroIdentity recorded{"/a/tools.lua", "h1", 1, "Second"};
    EXPECT_TRUE(registry.resolve("tools.lua:1", recorded).identity);
    registry.setScript({"/a/tools.lua", "h1", {"Second", "First"}});
    EXPECT_EQ(registry.resolve("tools.lua:1", recorded).problem, AliasProblem::RegistrationChanged);
    registry.setScript({"/a/tools.lua", "h9", {"First", "Second"}});
    EXPECT_EQ(registry.resolve("tools.lua:1", recorded).problem, AliasProblem::RegistrationChanged);
}

TEST(AutomationRegistry, TheBuiltinTemplaterKeepsKaraTemplaterLuasAliases)
{
    const std::string builtin(hikari::application::kBuiltinKaraokeTemplater);
    EXPECT_TRUE(hikari::application::isBuiltinScript(builtin));
    EXPECT_FALSE(hikari::application::isBuiltinScript("/a/kara-templater.lua"));
    EXPECT_EQ(hikari::application::scriptFileName(builtin), "kara-templater.lua");
    EXPECT_EQ(hikari::application::scriptFileName("/a/b/tools.lua"), "tools.lua");
    AutomationRegistry registry;
    registry.setScript({builtin, "", {"Apply karaoke template", "Apply karaoke template to selected lines"}});
    const auto selected = registry.resolve("kara-templater.lua:1");
    ASSERT_TRUE(selected.identity);
    EXPECT_EQ(selected.identity->scriptPath, builtin);
    EXPECT_EQ(selected.identity->legacyAlias(), "kara-templater.lua:1");
}

TEST_F(Manager, TheBuiltinTemplaterLoadsWithoutAFile)
{
    const std::string builtin(hikari::application::kBuiltinKaraokeTemplater);
    manager.load(builtin);
    ASSERT_TRUE(settled(builtin));
    const ScriptStatus s = status(builtin);
    ASSERT_EQ(s.state, ScriptStatus::State::Ready) << s.error;
    EXPECT_EQ(s.info.name, "Karaoke Templater");
    ASSERT_EQ(s.info.macros.size(), 2u);
    EXPECT_EQ(s.info.macros[0].name, "Apply karaoke template");
    EXPECT_EQ(s.info.macros[1].name, "Apply karaoke template to selected lines");
    EXPECT_TRUE(s.info.macros[0].hasValidate && s.info.macros[1].hasValidate);
    EXPECT_FALSE(manager.modifiedSinceLoad(builtin));
    EXPECT_TRUE(manager.reload(builtin));
    ASSERT_TRUE(settled(builtin));
    EXPECT_EQ(status(builtin).state, ScriptStatus::State::Ready);
}

TEST_F(Manager, ScriptsKeepLoadOrderAndMacrosRegistrationOrder)
{
    const auto a = fixture("host-fixture.lua");
    const auto b = std::string(HIKARI_EDGEBLUR_SCRIPT);
    manager.load(a);
    manager.load(b);
    ASSERT_TRUE(settled(a) && settled(b));
    const auto scripts = manager.scripts();
    ASSERT_EQ(scripts.size(), 2u);
    EXPECT_EQ(scripts[0].path, a);
    EXPECT_EQ(scripts[1].path, b);
    const auto macros = manager.registry().macros();
    ASSERT_GE(macros.size(), 10u);
    EXPECT_EQ(macros[0].name, "Dialog");
    EXPECT_EQ(macros[2].name, "Count");
    EXPECT_EQ(macros[2].legacyAlias(), "host-fixture.lua:2");
    EXPECT_EQ(macros.back().legacyAlias(), "macro-1-edgeblur.lua:0");
    const auto resolved = manager.registry().resolve("host-fixture.lua:2");
    ASSERT_TRUE(resolved.identity);
    EXPECT_EQ(resolved.identity->name, "Count");
    EXPECT_FALSE(resolved.identity->scriptSha256.empty());
}

TEST_F(Manager, ReloadIsVisibleAndRunsTheTopLevelAgain)
{
    const auto a = fixture("host-fixture.lua");
    manager.load(a);
    ASSERT_TRUE(settled(a));
    QStringList log;
    QObject::connect(manager.host(a), &LuaScriptHost::logged, [&](const QString &t) { log << t; });
    ASSERT_TRUE(manager.run(a, 2));
    ASSERT_TRUE(waitFor([&] { return !manager.busy() && !log.isEmpty(); }));
    EXPECT_EQ(log.value(0), "runs=1");
    std::vector<ScriptStatus::State> seen;
    manager.setObserver([&] { seen.push_back(status(a).state); });
    ASSERT_TRUE(manager.reload(a));
    EXPECT_EQ(status(a).generation, 2u);
    EXPECT_EQ(status(a).state, ScriptStatus::State::Loading) << "reloading shows";
    ASSERT_TRUE(settled(a));
    EXPECT_EQ(status(a).state, ScriptStatus::State::Ready);
    log.clear();
    ASSERT_TRUE(manager.run(a, 2));
    ASSERT_TRUE(waitFor([&] { return !manager.busy() && !log.isEmpty(); }));
    EXPECT_EQ(log.value(0), "runs=1") << "a fresh state: the top level ran again";
}

TEST_F(Manager, MissingScriptsAreListedWithTheirReason)
{
    const std::string missing = fixture("no-such-script.lua");
    manager.load(missing);
    ASSERT_TRUE(settled(missing));
    EXPECT_EQ(status(missing).state, ScriptStatus::State::LoadFailed);
    EXPECT_FALSE(status(missing).error.empty());
    EXPECT_EQ(manager.registry().resolve("no-such-script.lua:0").problem, AliasProblem::MissingScript);
}

TEST_F(Manager, OneMacroRunsApplicationWide)
{
    const auto a = fixture("host-fixture.lua");
    const auto b = std::string(HIKARI_EDGEBLUR_SCRIPT);
    manager.load(a);
    manager.load(b);
    ASSERT_TRUE(settled(a) && settled(b));
    ASSERT_TRUE(manager.run(a, 4));
    EXPECT_TRUE(manager.busy());
    EXPECT_FALSE(manager.run(b, 0)) << "another script's macro waits its turn";
    EXPECT_FALSE(manager.run(a, 2));
    manager.cancel();
    ASSERT_TRUE(waitFor([&] { return !manager.busy(); }));
    EXPECT_TRUE(manager.run(a, 2));
    ASSERT_TRUE(waitFor([&] { return !manager.busy(); }));
}

TEST_F(Manager, ACrashIsolatesItsScript)
{
    QTemporaryDir dir;
    const QString second = dir.filePath(QStringLiteral("counter.lua"));
    writeScript(second, "n = 0\naegisub.register_macro('Count', '', function() n = n + 1 aegisub.debug.out('n=%d', n) end)\n");
    const auto a = fixture("host-fixture.lua");
    const auto b = second.toStdString();
    manager.load(a);
    manager.load(b);
    ASSERT_TRUE(settled(a) && settled(b));
    QStringList log;
    QObject::connect(manager.host(b), &LuaScriptHost::logged, [&](const QString &t) { log << t; });
    ASSERT_TRUE(manager.run(b, 0));
    ASSERT_TRUE(waitFor([&] { return !manager.busy(); }));
    ASSERT_TRUE(manager.run(a, 5));
    ASSERT_TRUE(waitFor([&] { return status(a).state == ScriptStatus::State::Unavailable; }));
    EXPECT_EQ(status(b).state, ScriptStatus::State::Ready);
    ASSERT_TRUE(manager.run(b, 0));
    ASSERT_TRUE(waitFor([&] { return !manager.busy() && log.size() == 2; }));
    EXPECT_EQ(log, (QStringList{"n=1", "n=2"})) << "the other script kept its state";
}

TEST_F(Manager, TheTraceLevelFiltersDebugOutput)
{
    QTemporaryDir dir;
    const QString script = dir.filePath(QStringLiteral("levels.lua"));
    writeScript(script, "aegisub.register_macro('Levels', '', function() aegisub.debug.out(3, 'three') "
                        "aegisub.debug.out(4, 'four') end)\n");
    const auto path = script.toStdString();
    QStringList log;
    QObject::connect(&manager, &AutomationManager::logged,
                     [&](const QString &, const QString &t, int level) { log << QStringLiteral("%1 %2").arg(level).arg(t); });
    manager.load(path);
    ASSERT_TRUE(settled(path));
    ASSERT_TRUE(manager.run(path, 0));
    ASSERT_TRUE(waitFor([&] { return !manager.busy(); }));
    EXPECT_EQ(log, (QStringList{"3 three"})) << "the default level is 3";
    const auto generation = status(path).generation;
    manager.setTraceLevel(4);
    EXPECT_EQ(status(path).generation, generation + 1) << "reloaded with the new level";
    ASSERT_TRUE(settled(path));
    log.clear();
    ASSERT_TRUE(manager.run(path, 0));
    ASSERT_TRUE(waitFor([&] { return !manager.busy(); }));
    EXPECT_EQ(log, (QStringList{"3 three", "4 four"}));
    manager.setTraceLevel(4);
    EXPECT_EQ(status(path).generation, generation + 1) << "the same level reloads nothing";
}

TEST_F(Manager, PerScriptProcessCostIsMeasured)
{
    QTemporaryDir dir;
    std::vector<std::string> paths;
    for (int i = 0; i < 6; ++i) {
        const QString path = dir.filePath(QStringLiteral("script%1.lua").arg(i));
        writeScript(path, "aegisub.register_macro('Macro', '', function() end)\n");
        paths.push_back(path.toStdString());
        manager.load(paths.back());
    }
    std::set<qint64> pids;
    std::int64_t total = 0;
    for (const auto &p : paths) {
        ASSERT_TRUE(settled(p));
        const LuaScriptHost *h = manager.host(p);
        const auto rss = backends::processMemory(h->processId()).residentBytes;
        pids.insert(h->processId());
        total += rss;
        EXPECT_GT(rss, 0);
        std::fprintf(stderr, "helper %lld: loaded in %.1f ms, resident %.1f MiB\n", static_cast<long long>(h->processId()),
                     h->loadMs(), rss / 1048576.0);
    }
    EXPECT_EQ(pids.size(), paths.size()) << "one process per script";
    std::fprintf(stderr, "6 loaded scripts: %.1f MiB resident in their helpers\n", total / 1048576.0);
}

namespace {
constexpr int kWaitForCancel = 4, kStuck = 10, kCount = 2;
}

TEST_F(Manager, ACooperativeCancelNeedsNoForceStop)
{
    manager.setGracePeriod(300);
    const auto a = fixture("host-fixture.lua");
    manager.load(a);
    ASSERT_TRUE(settled(a));
    std::optional<LuaScriptHost::RunOutcome> outcome;
    QObject::connect(&manager, &AutomationManager::runFinished,
                     [&](const QString &, LuaScriptHost::RunOutcome o, const QString &) { outcome = o; });
    ASSERT_TRUE(manager.run(a, kWaitForCancel));
    manager.cancel();
    ASSERT_TRUE(waitFor([&] { return outcome.has_value(); }));
    EXPECT_EQ(*outcome, LuaScriptHost::RunOutcome::Cancelled);
    EXPECT_FALSE(status(a).forceStopOffered);
    EXPECT_EQ(status(a).state, ScriptStatus::State::Ready) << "the script keeps its helper and state";
}

TEST_F(Manager, AStuckNativeCallIsOfferedForceStopButNeverKilledAutomatically)
{
    manager.setGracePeriod(300);
    QTemporaryDir dir;
    const QString other = dir.filePath(QStringLiteral("other.lua"));
    writeScript(other, "n = 0\naegisub.register_macro('Count', '', function() n = n + 1 aegisub.debug.out('n=%d', n) end)\n");
    const auto a = fixture("host-fixture.lua");
    const auto b = other.toStdString();
    manager.load(a);
    manager.load(b);
    ASSERT_TRUE(settled(a) && settled(b));
    QStringList log;
    QObject::connect(manager.host(b), &LuaScriptHost::logged, [&](const QString &t) { log << t; });
    ASSERT_TRUE(manager.run(b, 0));
    ASSERT_TRUE(waitFor([&] { return !manager.busy(); }));

    std::optional<LuaScriptHost::RunOutcome> outcome;
    QObject::connect(&manager, &AutomationManager::runFinished,
                     [&](const QString &, LuaScriptHost::RunOutcome o, const QString &) { outcome = o; });
    ASSERT_TRUE(manager.run(a, kStuck));
    QElapsedTimer t;
    t.start();
    manager.cancel();
    EXPECT_FALSE(manager.forceStop(a)) << "not before the grace period";
    ASSERT_TRUE(waitFor([&] { return status(a).forceStopOffered; }, 5'000));
    EXPECT_GE(t.elapsed(), 250);
    waitFor([] { return false; }, 600);
    EXPECT_EQ(status(a).state, ScriptStatus::State::Running);
    EXPECT_FALSE(outcome.has_value());

    ASSERT_TRUE(manager.forceStop(a));
    ASSERT_TRUE(outcome.has_value());
    EXPECT_EQ(*outcome, LuaScriptHost::RunOutcome::ForceStopped);
    EXPECT_EQ(status(a).state, ScriptStatus::State::Unavailable) << "an explicit restart is needed";
    EXPECT_FALSE(manager.run(a, kCount));
    EXPECT_EQ(status(b).state, ScriptStatus::State::Ready) << "the other script is unaffected";
    ASSERT_TRUE(manager.run(b, 0));
    ASSERT_TRUE(waitFor([&] { return !manager.busy() && log.size() == 2; }));
    EXPECT_EQ(log, (QStringList{"n=1", "n=2"}));

    ASSERT_TRUE(manager.reload(a));
    ASSERT_TRUE(settled(a));
    EXPECT_EQ(status(a).state, ScriptStatus::State::Ready);
}

TEST_F(Manager, QuitTerminatesOnlyHelpersStillRunningAtTheDeadline)
{
    const auto a = fixture("host-fixture.lua");
    manager.load(a);
    ASSERT_TRUE(settled(a));
    ASSERT_TRUE(manager.run(a, kStuck));
    QElapsedTimer t;
    t.start();
    const auto terminated = manager.shutdown(500);
    EXPECT_GE(t.elapsed(), 450) << "it waited for a cooperative exit first";
    EXPECT_LT(t.elapsed(), 5'000);
    EXPECT_EQ(terminated, std::vector<std::string>{a});
    EXPECT_EQ(status(a).state, ScriptStatus::State::Unavailable);
    EXPECT_FALSE(manager.run(a, kCount)) << "no new runs while quitting";
}

TEST_F(Manager, QuitWithCooperativeScriptsTerminatesNothing)
{
    const auto a = fixture("host-fixture.lua");
    manager.load(a);
    ASSERT_TRUE(settled(a));
    ASSERT_TRUE(manager.run(a, kWaitForCancel));
    EXPECT_TRUE(manager.shutdown(2'000).empty()) << "it stopped cooperatively";
    EXPECT_EQ(status(a).state, ScriptStatus::State::Ready);
}
