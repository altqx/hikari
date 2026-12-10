#include "hikari/backends/helper_protocol.h"
#include "hikari/backends/lua_protocol.h"
#include "hikari/backends/lua_script_host.h"
#include "hikari/application/automation_services.h"
#include "hikari/application/macro_transaction.h"
#include "hikari/application/select_lines.h"
#include "hikari/core/ass_load.h"
#include "hikari/core/ass_save.h"
#include "hikari/core/style.h"

#include <QCoreApplication>
#include <QCryptographicHash>
#include <QDir>
#include <QDirIterator>
#include <QFile>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QTcpServer>
#include <QTcpSocket>
#include <QTemporaryDir>
#include <QTimer>
#include <QElapsedTimer>
#include <gtest/gtest.h>

#include <algorithm>
#include <cstring>
#include <cstdio>
#include <functional>
#include <map>
#include <random>
#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#else
#include <signal.h>
#endif
#include <optional>

using hikari::application::DialogRequest;
using hikari::application::DialogResult;
using hikari::backends::LuaScriptHost;
using namespace hikari::backends;

namespace {

bool waitFor(const std::function<bool()> &done, int ms = 10'000)
{
    QElapsedTimer t;
    t.start();
    while (!done() && t.elapsed() < ms)
        QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
    return done();
}

QString fixture(const char *name)
{
    return QStringLiteral(HIKARI_LUA_FIXTURES "/") + QString::fromUtf8(name);
}

struct RunRecord {
    std::optional<LuaScriptHost::RunOutcome> outcome;
    QString message;
    QStringList log;
    QStringList tasks;
    QList<double> progress;
    int withdrawn = 0;
};

class LuaHelper : public ::testing::Test {
protected:
    static void SetUpTestSuite()
    {
        static int argc = 1;
        static char name[] = "lua_helper_tests";
        static char *argv[] = {name, nullptr};
        if (!QCoreApplication::instance())
            new QCoreApplication(argc, argv);
    }

    std::unique_ptr<LuaScriptHost> load(const QString &script, LuaScriptHost::ServiceHandler services = {},
                                        const QString &include = QStringLiteral(HIKARI_LUA_INCLUDE))
    {
        auto host = std::make_unique<LuaScriptHost>(QStringLiteral(HIKARI_LUA_HELPER), script, include);
        host->setServiceHandler(std::move(services));
        host->setCompileCache(compileCache);
        QObject::connect(host.get(), &LuaScriptHost::logged, [this](const QString &t) { run.log << t; });
        QObject::connect(host.get(), &LuaScriptHost::taskChanged, [this](const QString &t) { run.tasks << t; });
        QObject::connect(host.get(), &LuaScriptHost::progressChanged, [this](double p) { run.progress << p; });
        QObject::connect(host.get(), &LuaScriptHost::dialogWithdrawn, [this] { ++run.withdrawn; });
        QObject::connect(host.get(), &LuaScriptHost::finished,
                         [this](LuaScriptHost::RunOutcome o, const QString &m) {
                             run.outcome = o;
                             run.message = m;
                         });
        host->load();
        waitFor([&] { return host->state() != LuaScriptHost::State::Loading; });
        return host;
    }

    int macro(const LuaScriptHost &host, const std::string &name)
    {
        for (std::size_t i = 0; i < host.info().macros.size(); ++i)
            if (host.info().macros[i].name == name)
                return static_cast<int>(i);
        ADD_FAILURE() << "no macro " << name;
        return -1;
    }

    bool runToEnd(LuaScriptHost &host, const std::string &name, int ms = 10'000)
    {
        run = {};
        if (!host.run(macro(host, name)))
            return false;
        return waitFor([&] { return run.outcome.has_value(); }, ms);
    }

    RunRecord run;
    QString compileCache;
};

TEST_F(LuaHelper, LoadsTheUnchangedBundledEdgeblurScript)
{
    auto host = load(QStringLiteral(HIKARI_EDGEBLUR_SCRIPT));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    const auto &info = host->info();
    EXPECT_EQ(info.name, "Add edgeblur");
    EXPECT_EQ(info.description, "A demo macro showing how to do simple line modification in Automation 4");
    EXPECT_EQ(info.author, "Niels Martin Hansen");
    EXPECT_EQ(info.version, "1");
    ASSERT_EQ(info.macros.size(), 1u);
    EXPECT_EQ(info.macros[0].name, "Add edgeblur");
    EXPECT_EQ(info.macros[0].description, "") << "legacy reads the description from the stack top";
    EXPECT_FALSE(info.macros[0].hasValidate);
}

TEST_F(LuaHelper, IncompatibleProtocolIsRefusedBeforeAnyScriptRuns)
{
    helper::HelperHost host(QStringLiteral(HIKARI_LUA_HELPER), {}, lua::kProtocolVersion + 1);
    std::optional<quint32> helperVersion;
    QObject::connect(&host, &helper::HelperHost::refused, [&](quint32 v) { helperVersion = v; });
    host.start();
    ASSERT_TRUE(waitFor([&] { return helperVersion.has_value(); }));
    EXPECT_EQ(*helperVersion, lua::kProtocolVersion);
    EXPECT_EQ(host.state(), helper::HelperHost::State::Refused);
}

TEST_F(LuaHelper, ScriptGlobalsAndMetadataUseLegacyCoercions)
{
    auto host = load(fixture("host-fixture.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    EXPECT_EQ(host->info().name, "Host fixture");
    EXPECT_EQ(host->info().description, "42");
    EXPECT_EQ(host->info().version, "");
    EXPECT_EQ(host->info().macros.size(), 11u);
}

TEST_F(LuaHelper, DialogRoundTripPreservesCoercionsFalseAndNil)
{
    auto host = load(fixture("host-fixture.lua"));
    std::optional<DialogRequest> asked;
    host->setDialogHandler([&](const DialogRequest &request, LuaScriptHost::DialogReply reply) {
        asked = request;
        DialogResult result;
        result.pressed = 1;
        result.values = {std::monostate{}, std::string("typed"), 99, 2.5, false, std::string("a")};
        reply(result);
    });
    ASSERT_TRUE(runToEnd(*host, "Dialog"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();

    ASSERT_TRUE(asked);
    ASSERT_EQ(asked->controls.size(), 6u);
    const auto &c = asked->controls;
    EXPECT_EQ(c[0].kind, "label");
    EXPECT_EQ(c[0].label, "Hello");
    EXPECT_EQ(c[1].kind, "edit") << "class is lowercased";
    EXPECT_EQ(c[1].text, "t") << "'text' overrides 'value'";
    EXPECT_EQ(c[1].x, 1) << "a numeric string is a number";
    EXPECT_EQ(c[1].width, 2);
    EXPECT_EQ(c[1].height, 1);
    EXPECT_EQ(c[2].name, "7") << "a number is a string";
    EXPECT_EQ(c[2].intValue, 12);
    EXPECT_EQ(c[2].intMin, INT_MIN) << "min >= max resets the range";
    EXPECT_EQ(c[2].intMax, INT_MAX);
    EXPECT_DOUBLE_EQ(c[3].number, 1.5);
    EXPECT_DOUBLE_EQ(c[3].step, 0.25);
    EXPECT_TRUE(c[4].checked);
    EXPECT_EQ(c[5].items, (std::vector<std::string>{"a", "3", "b"})) << "non-strings are skipped";
    EXPECT_EQ(c[5].text, "b");
    EXPECT_EQ(asked->buttons, (std::vector<std::string>{"Go", "Stop"}));
    EXPECT_EQ(asked->buttonIds, (std::vector<std::string>{"ok", "cancel"}));

    ASSERT_EQ(run.log.size(), 1);
    EXPECT_EQ(run.log[0].toStdString(),
              "button=boolean:false 7=number:99 f=number:2.5 flag=boolean:false pick=string:a text=string:typed")
        << "the cancel button is false; false survives; the label's nil leaves no key";
}

// Aegisub's LuaReadBack (auto4_lua_dialog.cpp at 5bc77e4f): false for no button or wxID_CANCEL, else the label.
TEST_F(LuaHelper, ScriptDialogsAnswerAsInAegisub)
{
    auto host = load(fixture("script-dialogs.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    int pressed = 0;
    std::optional<DialogRequest> asked;
    host->setDialogHandler([&](const DialogRequest &request, LuaScriptHost::DialogReply reply) {
        asked = request;
        auto result = hikari::application::initialDialogResult(request);
        result.pressed = pressed;
        reply(result);
    });
    struct Case {
        const char *macro;
        int pressed;
        const char *log;
    };
    const std::string semi = " al=number:50 bg=string:#000000 c1=boolean:false c2=boolean:false c3=boolean:false "
                             "c4=boolean:false tg=string:#000000";
    const std::string config = " logging.traceLevel=string:3 paths.logDir=string:?user/log "
                               "updates.updateInterval=number:302400 updates.updaterEnabled=boolean:true";
    const std::vector<std::pair<Case, std::string>> cases = {
        {{"GitSigns Configure", 0, "saved button=string:Save git_path=string:git"}, ""},
        {{"GitSigns Configure", 1, "not saved button=boolean:false git_path=string:git"}, "Cancel saves nothing"},
        {{"GitSigns Configure", -1, "not saved button=boolean:false git_path=string:git"}, "closed"},
        {{"SemiColorCalc", 0, "calculated button=string:Go"}, semi},
        {{"SemiColorCalc", 1, "calculated button=boolean:false"}, semi},
        {{"Toolbox install", 0, "install button=string: macro=string: module=string:"}, ""},
        {{"Toolbox install", 1, "nothing button=boolean:false macro=string: module=string:"}, ""},
        {{"Toolbox confirm", 0, "confirmed button=string:Yes"}, ""},
        {{"Toolbox confirm", 1, "declined button=boolean:false"}, ""},
        {{"Toolbox feed trust", 0, "feed button=string:Trust"}, ""},
        {{"Toolbox feed trust", 1, "feed button=string:Fetch once"}, ""},
        {{"Toolbox feed trust", 3, "feed button=boolean:false"}, ""},
        {{"Toolbox config", 0, "applied button=string:Save"}, config},
        {{"Toolbox config", 1, "applied button=string:Restore defaults"}, config},
        {{"Toolbox config", 2, "closed button=boolean:false"}, config},
        {{"Ok only", 0, "ok-only button=string:Go"}, ""},
        {{"Ok only", -1, "ok-only button=boolean:false"}, "Esc never presses a button"},
        {{"Unknown id", 0, "unknown button=string:A"}, "an id Aegisub does not know names no button"},
        {{"Unknown id", 1, "unknown button=boolean:false"}, ""},
        {{"Affirmative ids", 1, "affirmative button=string:&Yes"}, "the label keeps its &"},
        {{"Affirmative ids", 3, "affirmative button=string:Close"}, "close is not cancel"},
    };
    for (const auto &[c, rest] : cases) {
        pressed = c.pressed;
        ASSERT_TRUE(runToEnd(*host, c.macro)) << c.macro;
        EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << c.macro << run.message.toStdString();
        const std::string want = std::string(c.log) + (rest.empty() || rest[0] != ' ' ? "" : rest);
        EXPECT_EQ(run.log.value(0).toStdString(), want) << c.macro << " pressed " << c.pressed << " " << rest;
    }

    ASSERT_TRUE(runToEnd(*host, "GitSigns Configure"));
    EXPECT_EQ(asked->buttonIds, (std::vector<std::string>{"ok", "cancel"}));
    ASSERT_TRUE(runToEnd(*host, "Toolbox install"));
    EXPECT_TRUE(asked->buttons.empty());
    EXPECT_TRUE(asked->buttonIds.empty());
    ASSERT_TRUE(runToEnd(*host, "Unknown id"));
    EXPECT_EQ(asked->buttonIds, (std::vector<std::string>{"", "cancel"}));
    ASSERT_TRUE(runToEnd(*host, "Affirmative ids"));
    EXPECT_EQ(asked->buttonIds, (std::vector<std::string>{"", "yes", "save", "close"}));
    ASSERT_TRUE(runToEnd(*host, "SemiColorCalc"));
    ASSERT_EQ(asked->controls.size(), 11u);
    for (const auto &c : asked->controls)
        if (c.kind == "floatedit")
            EXPECT_DOUBLE_EQ(c.step, 1.0) << "AD1-float-step: the step reaches the dialog";

    asked.reset();
    ASSERT_TRUE(runToEnd(*host, "Invalid id"));
    EXPECT_FALSE(asked) << "an id naming no button is an error before anything shows";
    EXPECT_EQ(run.log.value(0).toStdString(), "invalid false Invalid button for id ok");
}

TEST_F(LuaHelper, DefaultButtonsReturnEmptyStringOrFalse)
{
    auto host = load(fixture("host-fixture.lua"));
    int pressed = 0;
    host->setDialogHandler([&](const DialogRequest &request, LuaScriptHost::DialogReply reply) {
        EXPECT_TRUE(request.buttons.empty());
        auto result = hikari::application::initialDialogResult(request);
        result.pressed = pressed;
        reply(result);
    });
    ASSERT_TRUE(runToEnd(*host, "Default buttons"));
    EXPECT_EQ(run.log.value(0).toStdString(), "button=string: e=string:x") << "OK returns its empty label";
    pressed = 1;
    ASSERT_TRUE(runToEnd(*host, "Default buttons"));
    EXPECT_EQ(run.log.value(0).toStdString(), "button=boolean:false e=string:x") << "Cancel returns false";
    pressed = -1;
    ASSERT_TRUE(runToEnd(*host, "Default buttons"));
    EXPECT_EQ(run.log.value(0).toStdString(), "button=boolean:false e=string:x") << "closed returns false";
}

TEST_F(LuaHelper, ColourAndNumberControlsFollowTheLegacyCoercions)
{
    auto host = load(fixture("host-fixture.lua"));
    std::optional<DialogRequest> asked;
    host->setDialogHandler([&](const DialogRequest &request, LuaScriptHost::DialogReply reply) {
        asked = request;
        auto result = hikari::application::initialDialogResult(request);
        result.pressed = 0;
        reply(result);
    });
    ASSERT_TRUE(runToEnd(*host, "Controls"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_TRUE(asked);
    const auto &c = asked->controls;
    EXPECT_EQ(c[0].text, "#FF0000") << "ASS &HBBGGRR&";
    EXPECT_EQ(c[1].text, "#00FF00") << "HTML, normalized to upper case";
    EXPECT_EQ(c[2].text, "#800000FF") << "#TTRRGGBB: ASS transparency first";
    EXPECT_EQ(c[3].text, "#FF0000") << "a decimal SSA colour";
    EXPECT_EQ(c[4].text, "#0F0000") << "legacy Upper() discards its result: a lowercase &h is not stripped";
    EXPECT_EQ(c[5].text, "#000000") << "malformed components stay 0";
    EXPECT_EQ(c[6].intValue, 10) << "NumCtrl clamps what it shows";
    EXPECT_DOUBLE_EQ(c[7].number, 0.0);
    EXPECT_DOUBLE_EQ(c[7].step, 0.5) << "carried to the dialog (AD1-float-step)";
    ASSERT_EQ(run.log.size(), 1);
    EXPECT_EQ(run.log[0].toStdString(),
              "button=string:OK al=string:&H40& alpha=string:#800000FF ass=string:#FF0000 clamped=number:10 "
              "decimal=string:#FF0000 f=number:0 html=string:#00FF00 junk=string:#000000 lower=string:#0F0000 "
              "tb=string:multi")
        << "colours come back normalized; the alpha class is an edit field";
}

TEST_F(LuaHelper, MalformedDialogResultFailsTheRun)
{
    auto host = load(fixture("host-fixture.lua"));
    host->setDialogHandler([&](const DialogRequest &, LuaScriptHost::DialogReply reply) {
        DialogResult wrong;
        wrong.pressed = 0;
        wrong.values = {42};
        reply(wrong);
    });
    ASSERT_TRUE(runToEnd(*host, "Default buttons"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Failed);
    EXPECT_TRUE(run.message.contains("malformed dialog result")) << run.message.toStdString();
}

TEST_F(LuaHelper, UnknownControlClassIsAScriptError)
{
    auto host = load(fixture("host-fixture.lua"));
    ASSERT_TRUE(runToEnd(*host, "Bad dialog"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Failed);
    EXPECT_TRUE(run.message.contains("bad control table entry")) << run.message.toStdString();
}

TEST_F(LuaHelper, ScriptStateIsKeptBetweenInvocations)
{
    auto host = load(fixture("host-fixture.lua"));
    ASSERT_TRUE(runToEnd(*host, "Count"));
    EXPECT_EQ(run.log, (QStringList{"runs=1", "level one"})) << "level 5 is above trace level 3";
    ASSERT_TRUE(runToEnd(*host, "Count"));
    EXPECT_EQ(run.log.value(0), "runs=2");
}

TEST_F(LuaHelper, CrashMarksTheScriptUnavailableWithoutRerun)
{
    auto host = load(fixture("host-fixture.lua"));
    ASSERT_TRUE(runToEnd(*host, "Count"));
    std::optional<QString> unavailable;
    QObject::connect(host.get(), &LuaScriptHost::unavailable, [&](const QString &r) { unavailable = r; });
    ASSERT_TRUE(runToEnd(*host, "Crash"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::HelperLost);
    ASSERT_TRUE(waitFor([&] { return unavailable.has_value(); }));
    EXPECT_EQ(host->state(), LuaScriptHost::State::Unavailable);
    const auto session = host->session();
    run = {};
    EXPECT_FALSE(host->run(0)) << "nothing runs until an explicit restart";

    host->restart();
    ASSERT_TRUE(waitFor([&] { return host->state() == LuaScriptHost::State::Ready; }));
    EXPECT_GT(host->session(), session) << "a new helper generation";
    ASSERT_TRUE(runToEnd(*host, "Count"));
    EXPECT_EQ(run.log.value(0), "runs=1") << "top-level code ran again; the old state is gone";
}

TEST_F(LuaHelper, ScriptCancelEndsTheRunCancelled)
{
    auto host = load(fixture("host-fixture.lua"));
    ASSERT_TRUE(runToEnd(*host, "Cancel self"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Cancelled);
}

TEST_F(LuaHelper, HostCancelIsLatchedEvenWhenTheScriptReturns)
{
    auto host = load(fixture("host-fixture.lua"));
    run = {};
    ASSERT_TRUE(host->run(macro(*host, "Wait for cancel")));
    host->cancel();
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Cancelled);
    EXPECT_EQ(run.log, QStringList{"saw cancel"});
}

TEST_F(LuaHelper, CancelWhileADialogWaitsWithdrawsItAndDropsTheLateAnswer)
{
    auto host = load(fixture("host-fixture.lua"));
    std::optional<LuaScriptHost::DialogReply> pending;
    DialogRequest request;
    host->setDialogHandler([&](const DialogRequest &r, LuaScriptHost::DialogReply reply) {
        request = r;
        pending = std::move(reply);
    });
    run = {};
    ASSERT_TRUE(host->run(macro(*host, "Default buttons")));
    ASSERT_TRUE(waitFor([&] { return pending.has_value(); }));
    host->cancel();
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Cancelled);
    EXPECT_EQ(run.withdrawn, 1);
    (*pending)(hikari::application::initialDialogResult(request));
    ASSERT_TRUE(runToEnd(*host, "Count"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << "the helper is still usable";
}

TEST_F(LuaHelper, ScriptOutputGoesToDiagnosticsNotTheProtocol)
{
    auto host = load(fixture("host-fixture.lua"));
    ASSERT_TRUE(runToEnd(*host, "Noisy"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, QStringList{"still framed"});
    EXPECT_EQ(run.progress, (QList<double>{10, 50})) << "legacy reports only increases";
    ASSERT_TRUE(waitFor([&] { return host->diagnostics().contains("on stderr"); }));
    EXPECT_TRUE(host->diagnostics().contains("print on stdout"));
    EXPECT_TRUE(host->diagnostics().contains("io.write on stdout"));
}

TEST_F(LuaHelper, RuntimeErrorCarriesATraceback)
{
    auto host = load(fixture("host-fixture.lua"));
    ASSERT_TRUE(runToEnd(*host, "Error"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Failed);
    EXPECT_TRUE(run.message.contains("\nscript failure\n")) << "the chunk location is stripped: " << run.message.toStdString();
    EXPECT_FALSE(run.message.contains("[string \"")) << run.message.toStdString();
    EXPECT_TRUE(run.message.contains(QStringLiteral("File \"%1\", line ").arg(fixture("host-fixture.lua"))))
        << run.message.toStdString();
}

TEST_F(LuaHelper, LoadFailuresAreReportedWithTheirReasons)
{
    auto syntax = load(fixture("syntax-error.lua"));
    EXPECT_EQ(syntax->state(), LuaScriptHost::State::LoadFailed);
    EXPECT_TRUE(syntax->lastError().startsWith("[string \"")) << syntax->lastError().toStdString();
    EXPECT_TRUE(syntax->lastError().contains("]:2: '=' expected near 'is'")) << syntax->lastError().toStdString();

    auto debug = load(fixture("load-time-debug.lua"));
    EXPECT_EQ(debug->state(), LuaScriptHost::State::LoadFailed) << "aegisub.debug exists only during a run";
    EXPECT_TRUE(debug->lastError().contains("Error initializing Lua script")) << debug->lastError().toStdString();

    auto twice = load(fixture("duplicate-macro.lua"));
    EXPECT_EQ(twice->state(), LuaScriptHost::State::LoadFailed);
    EXPECT_TRUE(twice->lastError().contains("Macro named 'Twice' is already defined in the script "
                                            "'duplicate-macro.lua'"))
        << twice->lastError().toStdString();

    auto missing = load(fixture("no-such-script.lua"));
    EXPECT_EQ(missing->state(), LuaScriptHost::State::LoadFailed);
}

constexpr std::string_view kMacroScript =
    "[Script Info]\n"
    "Title: macro\n"
    "ScriptType: v4.00+\n"
    "\n"
    "[V4+ Styles]\n"
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, "
    "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, "
    "MarginR, MarginV, Encoding\n"
    "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n"
    "\n"
    "[Events]\n"
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n"
    "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n"
    "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three\n";

hikari::application::EditSession macroSession()
{
    std::vector<std::byte> bytes(kMacroScript.size());
    std::memcpy(bytes.data(), kMacroScript.data(), bytes.size());
    return hikari::application::EditSession(hikari::core::loadAss(bytes).document);
}

std::vector<std::string> texts(const hikari::application::EditSession &s)
{
    std::vector<std::string> out;
    for (const auto *l : s.document().lines())
        out.emplace_back(l->text.begin(), l->text.end());
    return out;
}

TEST_F(LuaHelper, SelectOverlapsFindsWhatTheOverlappingLinesFieldFinds)
{
    using namespace hikari::application;
    auto host = load(QStringLiteral(HIKARI_AUTOLOAD_DIR "/select-overlaps.moon"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    std::mt19937 random(841);
    for (int file = 0; file < 40; ++file) {
        std::string script(kMacroScript.substr(0, kMacroScript.find("Dialogue:")));
        for (int i = 0; i < 30; ++i) {
            const int start = int(random() % 40) * 50, length = 50 + int(random() % 8) * 50;
            const auto time = [](int cs) {
                char buf[32];
                std::snprintf(buf, sizeof buf, "0:%02d:%02d.%02d", cs / 6000, cs / 100 % 60, cs % 100);
                return std::string(buf);
            };
            script += std::string(random() % 5 == 0 ? "Comment: " : "Dialogue: ") + "0," + time(start) + "," +
                      time(start + length) + ",Default,,0,0,0,,l" + std::to_string(i) + "\n";
        }
        std::vector<std::byte> bytes(script.size());
        std::memcpy(bytes.data(), script.data(), bytes.size());
        EditSession byScript(hikari::core::loadAss(bytes).document);
        EditSession native(hikari::core::loadAss(bytes).document);
        const auto first = byScript.document().lines()[0]->id;
        byScript.setSelection(Selection{first, {first}});
        const auto snapshot = snapshotForMacro(byScript);
        ASSERT_TRUE(snapshot);
        run = {};
        byScript.setReadOnly(true);
        ASSERT_TRUE(host->run(0, *snapshot));
        ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
        byScript.setReadOnly(false);
        ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
        ASSERT_TRUE(host->lastResult());
        ASSERT_TRUE(applyMacroResult(byScript, *snapshot, *host->lastResult(), "Select overlaps"));
        SelectLinesSettings settings;
        settings.field = SelectLinesSettings::Field::Overlaps;
        ASSERT_TRUE(selectLines(native, settings));
        ASSERT_FALSE(native.selection().selected.empty());
        EXPECT_EQ(native.selection().selected, byScript.selection().selected) << script;
    }
}

TEST_F(LuaHelper, EdgeblurAppliesToTheSelectedLinesAsOneUndoStep)
{
    using namespace hikari::application;
    auto session = macroSession();
    const hikari::core::LineId l1{1}, l2{2}, l3{3};
    session.setSelection(Selection{l3, {l1, l3}});
    auto host = load(QStringLiteral(HIKARI_EDGEBLUR_SCRIPT));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    const auto snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    run = {};
    session.setReadOnly(true);
    ASSERT_TRUE(host->run(0, *snapshot));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    session.setReadOnly(false);
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_TRUE(host->lastResult());
    const auto steps = session.historySize();
    ASSERT_TRUE(applyMacroResult(session, *snapshot, *host->lastResult(), "Add edgeblur"));
    EXPECT_EQ(texts(session), (std::vector<std::string>{"{\\be1}one", "two", "{\\be1}three"}));
    EXPECT_EQ(session.historySize(), steps + 1);
    EXPECT_EQ(session.document().lines()[1]->id, l2);
    EXPECT_EQ(session.selection().selected, (std::set<hikari::core::LineId>{l1, l3}));
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(texts(session), (std::vector<std::string>{"one", "two", "three"}));
}

TEST_F(LuaHelper, StagedSubtitlesFollowTheLegacyObject)
{
    using namespace hikari::application;
    auto session = macroSession();
    session.setSelection(Selection{hikari::core::LineId{1}, {hikari::core::LineId{1}}});
    auto host = load(fixture("subs-api.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    const auto snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    run = {};
    ASSERT_TRUE(host->run(macro(*host, "Edit"), *snapshot));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    const auto &result = *host->lastResult();
    ASSERT_EQ(result.dialogues.size(), 4u);
    EXPECT_EQ(result.dialogues[0].id, 0u);
    EXPECT_EQ(result.dialogues[1].id, 1u);
    EXPECT_EQ(result.selected, std::vector<int>{4});
    EXPECT_EQ(result.active, 4);
    ASSERT_TRUE(applyMacroResult(session, *snapshot, result, "Edit"));
    EXPECT_EQ(texts(session), (std::vector<std::string>{"negative", "one!", "three", "appended"}));
    EXPECT_EQ(session.selection().active, session.document().lines()[0]->id);
}

TEST_F(LuaHelper, LineExtraIsReadWrittenAndSaved)
{
    using namespace hikari::application;
    const std::string_view script = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n"
                                    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                                    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=0=1}one\n"
                                    "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{=1}two\n"
                                    "\n[Aegisub Extradata]\nData: 0,k,efirst\nData: 1,k,esecond\n";
    const auto open = [](std::string_view text) {
        std::vector<std::byte> bytes(text.size());
        std::memcpy(bytes.data(), text.data(), bytes.size());
        return EditSession(hikari::core::loadAss(bytes).document);
    };
    auto session = open(script);
    auto host = load(fixture("extra.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    const auto runMacro = [&](const char *name, const MacroSnapshot &snapshot) {
        run = {};
        return host->run(macro(*host, name), snapshot) && waitFor([&] { return run.outcome.has_value(); });
    };
    auto snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    ASSERT_TRUE(runMacro("Set", *snapshot));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_TRUE(applyMacroResult(session, *snapshot, *host->lastResult(), "Set"));
    const auto bytes = hikari::core::encodeAss(session.document());
    const std::string saved(reinterpret_cast<const char *>(bytes.data()), bytes.size());
    EXPECT_NE(saved.find(",,{=1=2=3}one\n"), std::string::npos) << saved;
    EXPECT_NE(saved.find(",,two\n"), std::string::npos) << saved;
    EXPECT_NE(saved.find("Data: 1,k,esecond\nData: 2,hikari.set,u93RC/G.]:#-\nData: 3,number,e5\n"),
              std::string::npos) << saved;

    session = open(saved);
    snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    ASSERT_TRUE(runMacro("Check", *snapshot));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_TRUE(runMacro("Not a table", *snapshot));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Failed);
    EXPECT_TRUE(run.message.contains(QStringLiteral("dialogue extradata must be a table"))) << run.message.toStdString();
}

TEST_F(LuaHelper, BorderStylesRoundTripAsIntegers)
{
    using namespace hikari::application;
    const std::string_view script =
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, "
        "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, "
        "MarginR, MarginV, Encoding\n"
        "Style: Outline,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n"
        "Style: Box,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,3,2,2,2,10,10,10,1\n"
        "Style: Lines,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,4,2,2,2,10,10,10,1\n"
        "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
        "Dialogue: 0,0:00:01.00,0:00:02.00,Outline,,0,0,0,,one\n";
    std::vector<std::byte> bytes(script.size());
    std::memcpy(bytes.data(), script.data(), bytes.size());
    EditSession session(hikari::core::loadAss(bytes).document);
    auto host = load(fixture("border-style.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    const auto snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    run = {};
    ASSERT_TRUE(host->run(macro(*host, "Rewrite styles"), *snapshot));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_TRUE(applyMacroResult(session, *snapshot, *host->lastResult(), "Rewrite styles"));
    const auto styles = hikari::core::decodeStyles(session.document());
    ASSERT_EQ(styles.size(), 3u);
    EXPECT_EQ(styles[0].borderStyle, 1);
    EXPECT_EQ(styles[1].borderStyle, 3);
    EXPECT_EQ(styles[2].borderStyle, 4);
}

TEST_F(LuaHelper, GeneratedLineMarksAndTheReportRoundTrip)
{
    using namespace hikari::application;
    auto session = macroSession();
    auto host = load(fixture("hikari-api.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    auto snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    run = {};
    ASSERT_TRUE(host->run(macro(*host, "Mark"), *snapshot));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    const auto &result = *host->lastResult();
    ASSERT_EQ(result.dialogues.size(), 5u);
    EXPECT_EQ(result.dialogues[0].generatedFrom, 0u);
    EXPECT_EQ(result.dialogues[3].generatedFrom, 1u);
    EXPECT_EQ(result.dialogues[4].generatedFrom, 1u);
    EXPECT_EQ(result.report, "marked");
    ASSERT_TRUE(applyMacroResult(session, *snapshot, result, "Mark"));
    const auto &lines = session.document().lines();
    ASSERT_EQ(lines.size(), 5u);
    EXPECT_EQ(lines[3]->generatedFrom, lines[0]->id);
    EXPECT_EQ(lines[4]->generatedFrom, lines[0]->id);
    EXPECT_FALSE(lines[0]->generatedFrom.value);

    snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    run = {};
    ASSERT_TRUE(host->run(macro(*host, "Sources"), *snapshot));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(host->lastResult()->report, "8=5,9=5");

    ASSERT_TRUE(session.undo());
    for (const auto *l : session.document().lines())
        EXPECT_FALSE(l->generatedFrom.value);
}

TEST_F(LuaHelper, ValidationDecidesWhetherTheMacroRuns)
{
    using namespace hikari::application;
    auto session = macroSession();
    const hikari::core::LineId l1{1}, l2{2};
    session.setSelection(Selection{l1, {l1}});
    auto host = load(fixture("validation.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    EXPECT_TRUE(host->info().macros[0].hasValidate);
    auto runValidated = [&](const char *name, bool validateFirst = true) {
        run = {};
        const auto snapshot = snapshotForMacro(session);
        return snapshot && host->run(macro(*host, name), *snapshot, validateFirst) &&
               waitFor([&] { return run.outcome.has_value(); });
    };
    ASSERT_TRUE(runValidated("One line"));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log.value(0), QStringLiteral("validated 6 1 4"));
    EXPECT_TRUE(host->lastResult()->valid);
    EXPECT_EQ(host->lastResult()->dialogues[0].text, "ran:one");

    session.setSelection(Selection{l1, {l1, l2}});
    ASSERT_TRUE(runValidated("One line"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::NotValid);
    EXPECT_TRUE(run.message.isEmpty());
    ASSERT_TRUE(host->lastResult());
    EXPECT_FALSE(host->lastResult()->valid);
    EXPECT_TRUE(host->lastResult()->dialogues.empty());
    ASSERT_TRUE(runValidated("Never"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::NotValid);
    EXPECT_TRUE(host->lastResult()->dialogues.empty());

    ASSERT_TRUE(runValidated("Broken"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::NotValid);
    EXPECT_TRUE(run.message.startsWith(QStringLiteral("Runtime error in Lua macro validation function:\n")))
        << run.message.toStdString();
    EXPECT_TRUE(run.message.contains(QStringLiteral("validation broke")));

    ASSERT_TRUE(runValidated("Unvalidated"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok);
    ASSERT_TRUE(runValidated("Never", false));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok);
    EXPECT_EQ(host->lastResult()->dialogues[0].text, "should not run");
}

TEST_F(LuaHelper, ValidationEditsReachTheMacroAsOneStep)
{
    using namespace hikari::application;
    auto session = macroSession();
    const hikari::core::LineId l1{1};
    session.setSelection(Selection{l1, {l1}});
    auto host = load(fixture("validation.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    const auto snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    EXPECT_EQ(snapshot->selected, std::vector<int>{4});
    run = {};
    ASSERT_TRUE(host->run(macro(*host, "Edits while validating"), *snapshot, true));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    const auto steps = session.historySize();
    ASSERT_TRUE(applyMacroResult(session, *snapshot, *host->lastResult(), "Edits while validating"));
    EXPECT_EQ(session.historySize(), steps + 1);
    EXPECT_EQ(texts(session)[0], "one|5|5|Validated");
    EXPECT_EQ(session.document().scriptInfo(u8"Validated"), std::u8string(u8"yes"));
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(texts(session)[0], "one");
    EXPECT_FALSE(session.document().scriptInfo(u8"Validated"));
}

TEST_F(LuaHelper, ValidationEditsAreDroppedWhenItAnswersFalse)
{
    using namespace hikari::application;
    auto session = macroSession();
    const hikari::core::LineId l1{1};
    session.setSelection(Selection{l1, {l1}});
    auto host = load(fixture("validation.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    const auto steps = session.historySize();
    const bool dirty = session.isDirty();
    const auto before = texts(session);
    for (const char *name : {"Edits then false", "Edits then error"}) {
        SCOPED_TRACE(name);
        const auto snapshot = snapshotForMacro(session);
        ASSERT_TRUE(snapshot);
        run = {};
        ASSERT_TRUE(host->run(macro(*host, name), *snapshot, true));
        ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
        EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::NotValid);
        ASSERT_TRUE(host->lastResult());
        const auto &result = *host->lastResult();
        EXPECT_FALSE(result.valid);
        EXPECT_TRUE(result.info.empty());
        EXPECT_TRUE(result.styles.empty());
        EXPECT_TRUE(result.dialogues.empty());
        const auto applied = applyMacroResult(session, *snapshot, result, name);
        ASSERT_FALSE(applied);
        EXPECT_EQ(applied.error().refusal, CommandRefusal::Invalid);
        EXPECT_EQ(texts(session), before);
        EXPECT_FALSE(session.document().scriptInfo(u8"Validated"));
        EXPECT_EQ(session.historySize(), steps);
        EXPECT_EQ(session.isDirty(), dirty);
    }
}

TEST_F(LuaHelper, ValidateCallsOnlyTheValidationFunction)
{
    using namespace hikari::application;
    auto session = macroSession();
    const hikari::core::LineId l1{1}, l2{2};
    session.setSelection(Selection{l1, {l1}});
    auto host = load(fixture("validation.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    auto validate = [&](const char *name) {
        run = {};
        const auto snapshot = snapshotForMacro(session);
        return snapshot && host->validate(macro(*host, name), *snapshot) &&
               waitFor([&] { return run.outcome.has_value(); });
    };
    ASSERT_TRUE(validate("One line"));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log.value(0), QStringLiteral("validated 6 1 4"));
    ASSERT_TRUE(host->lastResult());
    EXPECT_TRUE(host->lastResult()->valid);
    EXPECT_TRUE(host->lastResult()->dialogues.empty()) << "the macro did not run";
    EXPECT_TRUE(host->lastResult()->info.empty());

    ASSERT_TRUE(validate("Edits while validating"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok);
    EXPECT_TRUE(host->lastResult()->info.empty());

    session.setSelection(Selection{l1, {l1, l2}});
    ASSERT_TRUE(validate("One line"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::NotValid);
    EXPECT_TRUE(run.message.isEmpty());
    ASSERT_TRUE(validate("Broken"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::NotValid);
    EXPECT_TRUE(run.message.startsWith(QStringLiteral("Runtime error in Lua macro validation function:\n")));
    ASSERT_TRUE(validate("Unvalidated"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok);
    EXPECT_TRUE(host->lastResult()->dialogues.empty());
    EXPECT_EQ(host->state(), LuaScriptHost::State::Ready);
}

TEST_F(LuaHelper, LoadListsTheFilesTheTopLevelLoaded)
{
    auto host = load(fixture("dependencies/main.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    const QDir dir(fixture("dependencies"));
    auto canonical = [&](const char *name) {
        return QDir::toNativeSeparators(QFileInfo(dir.filePath(QLatin1String(name))).canonicalFilePath()).toStdString();
    };
    EXPECT_EQ(host->info().loadedFiles,
              (std::vector<std::string>{canonical("dep.lua"), canonical("nested.lua"), canonical("included.lua")}));
    ASSERT_TRUE(runToEnd(*host, "Main"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(host->info().loadedFiles.size(), 3u);
}

TEST_F(LuaHelper, SubInspectorMeasuresARenderedLine)
{
    auto session = macroSession();
    session.setSelection(hikari::application::Selection{hikari::core::LineId{1}, {hikari::core::LineId{1}}});
    auto host = load(fixture("subinspector.lua"),
                     [](const hikari::application::HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
                         hikari::application::HostServiceReply out = hikari::application::HostServiceReply::unavailable();
                         if (r.service == hikari::application::HostService::DecodePath) {
                             out = {};
                             out.strings = {r.strings.at(0)};
                         }
                         reply(out);
                     });
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    const auto snapshot = hikari::application::snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    run = {};
    ASSERT_TRUE(host->run(macro(*host, "Bounds"), *snapshot));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, QStringList{"1,true,true"});
}

TEST_F(LuaHelper, StagedSubtitlesRaiseTheLegacyErrors)
{
    auto session = macroSession();
    auto host = load(fixture("subs-api.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    auto snapshot = *hikari::application::snapshotForMacro(session);
    const auto failure = [&](const char *name) {
        run = {};
        EXPECT_TRUE(host->run(macro(*host, name), snapshot));
        EXPECT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
        EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Failed) << name;
        EXPECT_FALSE(host->lastResult()) << name;
        return run.message.toStdString();
    };
    EXPECT_NE(failure("Out of range").find("Line index is out of range"), std::string::npos);
    EXPECT_NE(failure("Wrong class").find("Cannot add a line of class dialogs to a field of class info"),
              std::string::npos);
    EXPECT_NE(failure("Bad field").find("Invalid number 'layer' field in 'dialogue' class subtitle line"),
              std::string::npos);
    snapshot.canModify = false;
    EXPECT_NE(failure("Write").find("You cannot modify read-only subtitles"), std::string::npos);
}

struct FakeServices {
    std::vector<hikari::application::HostServiceRequest> requests;
    std::string clipboard;
    bool available = true;
    bool audio = true;
    std::int64_t peaksStatus = 0;
    std::vector<std::int64_t> resolution{1920, 1080};
    std::vector<std::int64_t> frameStarts = everyFortyMs();
    std::vector<std::byte> pixels{std::byte{0},    std::byte{0},    std::byte{0},    std::byte{0},
                                  std::byte{0x10}, std::byte{0x20}, std::byte{0x30}, std::byte{0x40}};

    static std::vector<std::int64_t> everyFortyMs()
    {
        std::vector<std::int64_t> starts;
        for (std::int64_t i = 0; i < 100; ++i)
            starts.push_back(i * 40);
        return starts;
    }
    hikari::application::AegisubFrameTimes frameTimes() const
    {
        return *hikari::application::AegisubFrameTimes::fromFrameStarts(frameStarts);
    }
    int count(hikari::application::HostService service) const
    {
        using hikari::application::HostServiceRequest;
        return static_cast<int>(std::ranges::count(requests, service, &HostServiceRequest::service));
    }

    LuaScriptHost::ServiceHandler handler()
    {
        return [this](const hikari::application::HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
            using hikari::application::HostService;
            using hikari::application::HostServiceReply;
            requests.push_back(r);
            if (!available)
                return reply(HostServiceReply::unavailable());
            HostServiceReply out;
            switch (r.service) {
            case HostService::FrameTimes: {
                const auto timecodes = frameTimes().timecodes();
                out.integers = {timecodes.numerator, timecodes.last};
                out.integers.insert(out.integers.end(), timecodes.startsMs.begin(), timecodes.startsMs.end());
                break;
            }
            case HostService::VideoSize: out.integers = {640, 360, 16, 9}; break;
            case HostService::Keyframes: out.integers = {0, 24, 48}; break;
            case HostService::AudioSelection: out.integers = {1000, 2000}; break;
            case HostService::ProjectProperties:
                out.integers = {12};
                out.strings = {"a.wav", "v.mkv", "k.txt", "t.txt"};
                out.numbers = {1.5};
                break;
            case HostService::FileName: out.strings = {"ep1.ass"}; break;
            case HostService::DecodePath: out.strings = {"/home/u/" + r.strings.at(0).substr(6)}; break;
            case HostService::Frame:
                out.integers = {2, 1};
                out.pixels = pixels;
                break;
            case HostService::FrameSize: out.integers = {2, 1}; break;
            case HostService::FramePixel: {
                const auto at = static_cast<std::size_t>(r.integers.at(2)) * 4;
                out.integers = {std::to_integer<std::int64_t>(pixels.at(at)),
                                std::to_integer<std::int64_t>(pixels.at(at + 1)),
                                std::to_integer<std::int64_t>(pixels.at(at + 2))};
                break;
            }
            case HostService::TextExtents: out.numbers = {10.5, 20, 4, 1}; break;
            case HostService::TextExtentsMany:
                for (std::size_t i = 0; i < r.strings.size(); ++i) {
                    out.integers.push_back(1);
                    out.numbers.insert(out.numbers.end(), {10.5 + static_cast<double>(i), 20, 4, 1});
                }
                break;
            case HostService::ClipboardGet: out.strings = {clipboard}; break;
            case HostService::ClipboardSet:
                clipboard = r.strings.at(0);
                out.integers = {1};
                break;
            case HostService::OpenFiles:
                out.strings = r.integers.at(0) ? std::vector<std::string>{"/d/a.txt", "/d/b.txt"}
                                               : std::vector<std::string>{"/d/a.txt"};
                break;
            case HostService::SaveFile: out.strings = {"/d/out.txt"}; break;
            case HostService::EditorCursor: out.integers = {7}; break;
            case HostService::EditorSelection: out.integers = {7, 3}; break;
            case HostService::EditorModified: out.integers = {1}; break;
            case HostService::ScriptResolution:
                if (resolution.empty())
                    return reply(HostServiceReply::unavailable());
                out.integers = resolution;
                break;
            case HostService::FrequencyPeaks:
                if (!audio)
                    return reply(HostServiceReply::unavailable());
                out.integers = {peaksStatus, 10, 20};
                out.numbers = {5, 6};
                break;
            default: break;
            }
            reply(std::move(out));
        };
    }
};

bool runMacro(LuaScriptHost &host, int index, const hikari::application::MacroSnapshot &snapshot, RunRecord &run)
{
    run = {};
    if (!host.run(index, snapshot))
        return false;
    return waitFor([&] { return run.outcome.has_value(); });
}

TEST_F(LuaHelper, MediaServicesAnswerInTheLegacyShapes)
{
    FakeServices services;
    auto host = load(fixture("services.lua"), services.handler());
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    ASSERT_TRUE(runMacro(*host, macro(*host, "Media"), {}, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_EQ(run.log.size(), 7);
    EXPECT_EQ(run.log[0], "25,980");
    EXPECT_EQ(run.log[1], "640,360,2,true");
    EXPECT_EQ(run.log[2], "3,24");
    EXPECT_EQ(run.log[3], "1000,2000");
    EXPECT_EQ(run.log[4], "12,v.mkv,a.wav,k.txt,t.txt,1.5,,");
    EXPECT_EQ(run.log[5], "ep1.ass,/home/u/x");
    EXPECT_EQ(run.log[6], "2,1,48,&H102030&,nil");
    for (const auto &r : services.requests) {
        EXPECT_EQ(r.script, fixture("services.lua").toStdString());
        EXPECT_EQ(r.run, services.requests.front().run);
        EXPECT_NE(r.run, 0u);
    }
    using hikari::application::HostService;
    EXPECT_EQ(services.requests.back().service, HostService::FramePixel);
    EXPECT_EQ(services.requests.back().integers, (std::vector<std::int64_t>{3, 1, 1, 0}));
    EXPECT_EQ(services.count(HostService::FrameSize), 1);
    EXPECT_EQ(services.count(HostService::Frame), 0) << "pixel reads never copy the frame";
}

TEST_F(LuaHelper, FrameTimesCrossOnceARunAndAnswerFromTheSameTable)
{
    using hikari::application::HostService;
    FakeServices services;
    services.frameStarts = {0, 33, 67, 100, 142, 183, 225, 300, 301, 400};
    auto host = load(fixture("services.lua"), services.handler());
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    ASSERT_TRUE(runMacro(*host, macro(*host, "Frame times"), {}, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    const auto times = services.frameTimes();
    QStringList expected;
    for (std::int64_t ms = -100; ms <= 700; ms += 7)
        expected << QString::number(times.frameFromMs(ms));
    for (std::int64_t frame = -3; frame <= 20; ++frame)
        expected << QString::number(times.msFromFrame(frame));
    EXPECT_EQ(run.log, QStringList{expected.join(QLatin1Char(','))});
    EXPECT_EQ(services.count(HostService::FrameTimes), 1);
    EXPECT_EQ(services.count(HostService::FrameFromMs) + services.count(HostService::MsFromFrame), 0);

    ASSERT_TRUE(runMacro(*host, macro(*host, "Frame times"), {}, run));
    EXPECT_EQ(services.count(HostService::FrameTimes), 2) << "each run reads the video's times afresh";
    services.available = false;
    ASSERT_TRUE(runMacro(*host, macro(*host, "Frame times"), {}, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log.value(0).count(QStringLiteral("nil")), expected.size());
    EXPECT_EQ(services.count(HostService::FrameTimes), 3) << "no video is asked once too";
}

TEST_F(LuaHelper, PixelReadsCrossOneAtATimeUntilTheFrameIsCopied)
{
    using hikari::application::HostService;
    FakeServices services;
    auto host = load(fixture("services.lua"), services.handler());
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    ASSERT_TRUE(runMacro(*host, macro(*host, "Pixel loop"), {}, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, (QStringList{"100,48,32,16,&H102030&,userdata,8"}));
    EXPECT_EQ(services.count(HostService::FrameSize), 1);
    EXPECT_EQ(services.count(HostService::FramePixel), 64);
    EXPECT_EQ(services.count(HostService::Frame), 1) << "copied once, then read in the helper";
}

TEST_F(LuaHelper, VersionAndFrameDataMatchTheFork)
{
    FakeServices services;
    auto host = load(fixture("services.lua"), services.handler());
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    ASSERT_TRUE(runMacro(*host, macro(*host, "Fork API"), {}, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, (QStringList{"3.5.1,3,5,1,9914", "48,32,16", "userdata,8,false,16,32,48,64"}));
}

TEST_F(LuaHelper, ScriptResolutionAsksTheHostWhileItIsMissing)
{
    using namespace hikari::application;
    using hikari::application::HostService;
    const auto withInfo = [](std::string_view extra) {
        std::string text(kMacroScript);
        text.insert(text.find("ScriptType"), extra);
        std::vector<std::byte> bytes(text.size());
        std::memcpy(bytes.data(), text.data(), bytes.size());
        return EditSession(hikari::core::loadAss(bytes).document);
    };
    const auto asked = [](const FakeServices &f) {
        std::vector<std::vector<std::int64_t>> out;
        for (const auto &r : f.requests)
            if (r.service == HostService::ScriptResolution)
                out.push_back(r.integers);
        return out;
    };
    FakeServices services;
    auto host = load(fixture("script-resolution.lua"), services.handler());
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();

    auto session = macroSession();
    auto snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    ASSERT_TRUE(runMacro(*host, macro(*host, "Read resolution"), *snapshot, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log.value(0), "1920 x 1080, 1920 x 1080, PlayResX=1920;PlayResY=1080");
    EXPECT_EQ(asked(services), (std::vector<std::vector<std::int64_t>>{{0, 0}}));
    ASSERT_TRUE(host->lastResult());
    auto info = snapshot->info;
    info.push_back({"PlayResX", "1920"});
    info.push_back({"PlayResY", "1080"});
    EXPECT_EQ(host->lastResult()->info, info);

    services.requests.clear();
    auto half = withInfo("PlayResY: 480\n");
    snapshot = snapshotForMacro(half);
    ASSERT_TRUE(runMacro(*host, macro(*host, "Read resolution"), *snapshot, run));
    EXPECT_EQ(run.log.value(0), "1920 x 1080, 1920 x 1080, PlayResY=1080;PlayResX=1920");
    EXPECT_EQ(asked(services), (std::vector<std::vector<std::int64_t>>{{0, 480}}));

    services.requests.clear();
    snapshot = snapshotForMacro(session);
    ASSERT_TRUE(runMacro(*host, macro(*host, "Karaskel head"), *snapshot, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log.value(0), "1920 x 1080");
    EXPECT_EQ(asked(services).size(), 1u);

    services.requests.clear();
    auto set = withInfo("PlayResX: 640\nPlayResY: 360\n");
    snapshot = snapshotForMacro(set);
    ASSERT_TRUE(runMacro(*host, macro(*host, "Read resolution"), *snapshot, run));
    EXPECT_EQ(run.log.value(0), "640 x 360, 640 x 360, PlayResX=640;PlayResY=360");
    EXPECT_TRUE(asked(services).empty());

    services.requests.clear();
    services.resolution.clear();
    snapshot = snapshotForMacro(half);
    ASSERT_TRUE(runMacro(*host, macro(*host, "Read resolution"), *snapshot, run));
    EXPECT_EQ(run.log.value(0), "640 x 480, 640 x 480, PlayResY=480;PlayResX=640");
    EXPECT_EQ(asked(services).size(), 1u);
    auto players = snapshot->info;
    players.push_back({"PlayResX", "640"});
    EXPECT_EQ(host->lastResult()->info, players);
    snapshot = snapshotForMacro(session);
    ASSERT_TRUE(runMacro(*host, macro(*host, "Read resolution"), *snapshot, run));
    EXPECT_EQ(run.log.value(0), "384 x 288, 384 x 288, PlayResX=384;PlayResY=288");
    auto bare = load(fixture("script-resolution.lua"));
    ASSERT_TRUE(runMacro(*bare, macro(*bare, "Read resolution"), *snapshot, run));
    EXPECT_EQ(run.log.value(0), "384 x 288, 384 x 288, PlayResX=384;PlayResY=288");
}

TEST_F(LuaHelper, UnavailableServicesReturnNil)
{
    FakeServices services;
    services.available = false;
    auto host = load(fixture("services.lua"), services.handler());
    ASSERT_TRUE(runMacro(*host, macro(*host, "Unavailable"), {}, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_EQ(run.log.size(), 1);
    EXPECT_EQ(run.log[0], "nil,nil,nil,nil,nil,nil,nil,nil,nil");
    auto bare = load(fixture("services.lua"));
    ASSERT_TRUE(runMacro(*bare, macro(*bare, "Unavailable"), {}, run));
    EXPECT_EQ(run.log.value(0), "nil,nil,nil,nil,nil,nil,nil,nil,nil");
}

struct FakeCatalog {
    std::map<std::string, std::string> entries;
    std::vector<hikari::application::HostServiceRequest> requests;

    LuaScriptHost::ServiceHandler handler()
    {
        return [this](const hikari::application::HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
            using hikari::application::HostServiceReply;
            if (r.service != hikari::application::HostService::Gettext)
                return reply(HostServiceReply::unavailable());
            requests.push_back(r);
            const std::string &source = r.strings.at(0);
            HostServiceReply out;
            const auto found = entries.find(source);
            out.strings = {found != entries.end() ? found->second : source.starts_with('\xff') ? std::string() : source};
            reply(std::move(out));
        };
    }
};

TEST_F(LuaHelper, GettextAsksTheHostWithTheLegacyArguments)
{
    FakeCatalog catalog;
    catalog.entries = {{"Search bar", "Pasek szukania"}};
    auto host = load(fixture("gettext.lua"), catalog.handler());
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    EXPECT_EQ(host->info().name, "Pasek szukania");
    ASSERT_FALSE(catalog.requests.empty());
    EXPECT_EQ(catalog.requests.front().run, 0u);
    EXPECT_EQ(catalog.requests.front().strings, std::vector<std::string>{"Search bar"});
    ASSERT_TRUE(runToEnd(*host, "Pasek szukania"));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_EQ(run.log.size(), 7);
    EXPECT_EQ(run.log[0], "Pasek szukania|Pasek szukania|no such key|%d element|12|");
    EXPECT_EQ(run.log[1], "3 element");
    EXPECT_EQ(run.log[2], "1|string");
    EXPECT_TRUE(run.log[3].startsWith("false|")) << run.log[3].toStdString();
    EXPECT_TRUE(run.log[3].contains("string expected, got no value")) << run.log[3].toStdString();
    EXPECT_TRUE(run.log[4].contains("string expected, got table")) << run.log[4].toStdString();
    EXPECT_EQ(run.log[5], "6|Search"); // the host gets every byte, Lua the text to its NUL
    EXPECT_EQ(run.log[6], "0");
    const auto nul = std::find_if(catalog.requests.begin(), catalog.requests.end(),
                                  [](const auto &r) { return r.strings.at(0).find('\0') != std::string::npos; });
    ASSERT_NE(nul, catalog.requests.end());
    EXPECT_EQ(nul->strings.at(0), std::string("Search\0bar", 10));

    catalog.entries = {{"Search bar", "Barre de recherche"}};
    ASSERT_TRUE(runToEnd(*host, "Pasek szukania"));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log.value(0), "Pasek szukania|Barre de recherche|no such key|%d element|12|");
    EXPECT_EQ(host->info().name, "Pasek szukania");
}

TEST_F(LuaHelper, GettextWithoutAnAnswerIsTheSource)
{
    auto host = load(fixture("gettext.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    EXPECT_EQ(host->info().name, "Search bar");
    ASSERT_TRUE(runToEnd(*host, "Search bar"));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log.value(0), "Search bar|Search bar|no such key|%d element|12|");
    EXPECT_EQ(run.log.value(6), "4");
}

TEST_F(LuaHelper, TextExtentsFollowTheLegacyChecks)
{
    FakeServices services;
    auto host = load(fixture("services.lua"), services.handler());
    auto session = macroSession();
    const auto snapshot = hikari::application::snapshotForMacro(session);
    ASSERT_TRUE(runMacro(*host, macro(*host, "Text"), *snapshot, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_EQ(run.log.size(), 5);
    EXPECT_EQ(run.log[0], "10.5,20,4,1");
    EXPECT_EQ(run.log[1], "0,0,0,0");
    EXPECT_EQ(run.log[2], "0");
    EXPECT_EQ(run.log[3], "First argument of text_extents must be a table");
    EXPECT_EQ(run.log[4], "Second argument of text_extents must be a string but is of type table");
    ASSERT_EQ(services.requests.size(), 1u);
    EXPECT_EQ(services.requests[0].strings, std::vector<std::string>{"Hello"});
    EXPECT_EQ(services.requests[0].style.at(0), "Default");
    EXPECT_EQ(services.requests[0].style.at(2), "20");
}

TEST_F(LuaHelper, TextIsMeasuredOnceARunAndBatchesTogether)
{
    using hikari::application::HostService;
    FakeServices services;
    auto host = load(fixture("services.lua"), services.handler());
    auto session = macroSession();
    const auto snapshot = hikari::application::snapshotForMacro(session);
    ASSERT_TRUE(runMacro(*host, macro(*host, "Measure many"), *snapshot, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, (QStringList{"10.5,10.5,10.5", "24,10.5,11.5,20,0,12.5,10.5", "0",
                                    "First argument of text_extents must be a table",
                                    "Second argument of text_extents must be a string but is of type nil"}));
    ASSERT_EQ(services.requests.size(), 3u);
    EXPECT_EQ(services.requests[0].service, HostService::TextExtents);
    EXPECT_EQ(services.requests[1].service, HostService::TextExtents);
    EXPECT_EQ(services.requests[1].strings, std::vector<std::string>{"World"});
    EXPECT_EQ(services.requests[2].service, HostService::TextExtentsMany);
    EXPECT_EQ(services.requests[2].strings, (std::vector<std::string>{"a", "b", "c"}));

    ASSERT_TRUE(runMacro(*host, macro(*host, "Measure many"), *snapshot, run));
    EXPECT_EQ(services.requests.size(), 6u) << "a new run measures afresh";
}

TEST_F(LuaHelper, ClipboardRoundTripsThroughTheFfiTable)
{
    FakeServices services;
    auto host = load(fixture("services.lua"), services.handler());
    ASSERT_TRUE(runMacro(*host, macro(*host, "Clipboard"), {}, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, (QStringList{"true", "copied"}));
    EXPECT_EQ(services.clipboard, "copied");
}

TEST_F(LuaHelper, FilePickersKeepTheLegacyArguments)
{
    FakeServices services;
    auto host = load(fixture("services.lua"), services.handler());
    ASSERT_TRUE(runMacro(*host, macro(*host, "Pickers"), {}, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, (QStringList{"2,/d/a.txt,/d/b.txt", "/d/a.txt", "/d/out.txt"}));
    ASSERT_EQ(services.requests.size(), 3u);
    // must_exist is toboolean(6) || isnil(6), and isnil is false past the stack top, so an omitted one is false.
    EXPECT_EQ(services.requests[0].strings, (std::vector<std::string>{"Open", "/d", "f.txt", "Text|*.txt"}));
    EXPECT_EQ(services.requests[0].integers, (std::vector<std::int64_t>{1, 0}));
    EXPECT_EQ(services.requests[1].integers, (std::vector<std::int64_t>{0, 0}));
    EXPECT_EQ(services.requests[2].integers, std::vector<std::int64_t>{0});
}

TEST_F(LuaHelper, EditorServicesUseOneBasedPositions)
{
    FakeServices services;
    auto host = load(fixture("services.lua"), services.handler());
    ASSERT_TRUE(runMacro(*host, macro(*host, "Gui"), {}, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, (QStringList{"8", "4,8", "true", "0"}));
    using hikari::application::HostService;
    std::vector<std::pair<HostService, std::vector<std::int64_t>>> writes;
    for (const auto &r : services.requests)
        if (r.service == HostService::SetEditorCursor || r.service == HostService::SetEditorSelection)
            writes.emplace_back(r.service, r.integers);
    ASSERT_EQ(writes.size(), 2u);
    EXPECT_EQ(writes[0].second, std::vector<std::int64_t>{4});
    EXPECT_EQ(writes[1].second, (std::vector<std::int64_t>{1, 3}));
    EXPECT_EQ(services.requests.back().strings, std::vector<std::string>{"busy"});
}

TEST_F(LuaHelper, KaraokeAndPeaksExistFromTheFirstRun)
{
    auto host = load(fixture("karaoke.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    ASSERT_TRUE(runMacro(*host, macro(*host, "Presence"), {}, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, QStringList{"nil,nil,function,function"});
}

TEST_F(LuaHelper, ParseKaraokeDataFollowsTheLegacyParser)
{
    auto host = load(fixture("karaoke.lua"));
    ASSERT_TRUE(runMacro(*host, macro(*host, "Karaoke"), {}, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok)
        << run.message.toStdString() << "\nlogged:\n" << run.log.join(QLatin1Char('\n')).toStdString();
    ASSERT_EQ(run.log.size(), 8);
    EXPECT_EQ(run.log[0].toStdString(), "0:0,0,0,,| 1:100,0,100,k,a|a 2:200,100,300,k,b|b 3:300,300,600,kf,c|c");
    EXPECT_EQ(run.log[1].toStdString(), "0:0,0,0,,| 1:100,0,100,k,{\\b1}ab{\\i1}c|abc 2:50,100,150,k,d|d");
    EXPECT_EQ(run.log[2].toStdString(), "0:0,0,0,,| 1:2500,0,2500,k,Hello {\\b1}world|Hello world");
    EXPECT_EQ(run.log[3].toStdString(), "0:0,0,0,,| 1:50,0,50,k,x|x");
    EXPECT_EQ(run.log[4].toStdString(), "true,dialogue,a");
    EXPECT_EQ(run.log[5].toStdString(), "You try to parse karaoke from non dialogue line");
    EXPECT_EQ(run.log[6].toStdString(), "You try to parse karaoke from non dialogue line");
    EXPECT_EQ(run.log[7].toStdString(), "Cannot convert non table value");
}

TEST_F(LuaHelper, AnUntaggedLinesSyllableRunsFromZeroToTheDuration)
{
    auto host = load(fixture("karaoke.lua"));
    ASSERT_TRUE(runMacro(*host, macro(*host, "Untagged"), {}, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, QStringList{"0,2500,2500"});
}

TEST_F(LuaHelper, TheAudioBoxKaraokeTextParses)
{
    auto host = load(fixture("karaoke.lua"));
    ASSERT_TRUE(runMacro(*host, macro(*host, "Karaoke text"), {}, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok)
        << run.message.toStdString() << "\nlogged:\n" << run.log.join(QLatin1Char('\n')).toStdString();
    ASSERT_EQ(run.log.size(), 3);
    EXPECT_EQ(run.log[0].toStdString(),
              "0:0,0,0,,| 1:200,0,200,kf,ka|ka 2:300,200,500,ko,ra|ra 3:500,500,1000,K,o|o 4:400,1000,1400,k,ke|ke");
    EXPECT_EQ(run.log[1].toStdString(), "0:0,0,0,,| 1:200,0,200,k,{\\fs20}ka|ka 2:300,200,500,k,{\\fs30}ra|ra "
                                        "3:100,500,600,k,{\\i1}o|o 4:400,600,1000,k,ke{\\i0}|ke");
    EXPECT_EQ(run.log[2].toStdString(), "0:0,0,0,,| 1:330,0,330,k,ka\\N|ka\\N 2:330,330,660,k,ra\\h|ra\\h "
                                        "3:340,660,1000,k,oke|oke");
}

TEST_F(LuaHelper, GetFrequencyPeaksKeepsTheLegacyChecks)
{
    FakeServices services;
    auto host = load(fixture("karaoke.lua"), services.handler());
    ASSERT_TRUE(runMacro(*host, macro(*host, "Peaks"), {}, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, (QStringList{"n=2,t=10;20,i=5;6", "n=1,t=10;20,i=", "n=2,t=10;20,i=5;6",
                                    "n=2,t=10;20,i=5;6", "n=1,t=,i=",
                                    "get_frequency_peaks start or end time less than zero",
                                    "Non number argument of function get_frequency_peaks",
                                    "Non number argument of function get_frequency_peaks"}));
    using hikari::application::HostService;
    std::vector<std::vector<std::int64_t>> asked;
    for (const auto &r : services.requests)
        if (r.service == HostService::FrequencyPeaks)
            asked.push_back(r.integers);
    EXPECT_EQ(asked, (std::vector<std::vector<std::int64_t>>{{0, 1000, 0, 100, 0},
                                                             {0, 1000, 0, 100, 1000},
                                                             {0, 1000, 0, 100, 0},
                                                             {1, 2000, 3, 4, 0},
                                                             {500, 500, 0, 0, 0},
                                                             {-1, 10, 0, 0, 0}}));

    services.peaksStatus = 1;
    ASSERT_TRUE(runMacro(*host, macro(*host, "Peaks"), {}, run));
    EXPECT_EQ(run.log.value(0), "get_frequency_peaks cannot get audio provider");
    EXPECT_EQ(run.log.value(5), "get_frequency_peaks cannot get audio provider");
    services.audio = false;
    ASSERT_TRUE(runMacro(*host, macro(*host, "Peaks"), {}, run));
    EXPECT_EQ(run.log.value(0), "get_frequency_peaks needs loaded audio by FFMS2");
    EXPECT_EQ(run.log.value(5), "get_frequency_peaks needs loaded audio by FFMS2");
    EXPECT_EQ(run.log.value(6), "Non number argument of function get_frequency_peaks");
}

TEST_F(LuaHelper, ServicesAnswerWhileTheTopLevelLoads)
{
    FakeServices services;
    auto host = load(fixture("services-load.lua"), services.handler());
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    EXPECT_EQ(host->info().name, "/home/u/name");
    ASSERT_EQ(services.requests.size(), 1u);
    EXPECT_EQ(services.requests[0].run, 0u);
}

TEST_F(LuaHelper, TheGuiKeepsRunningWhileAScriptAwaitsAService)
{
    std::optional<LuaScriptHost::ServiceReply> pending;
    auto host = load(fixture("services.lua"),
                     [&](const hikari::application::HostServiceRequest &, LuaScriptHost::ServiceReply reply) {
                         pending = std::move(reply);
                     });
    int ticks = 0;
    QTimer ticker;
    QObject::connect(&ticker, &QTimer::timeout, [&] { ++ticks; });
    ticker.start(10);
    run = {};
    ASSERT_TRUE(host->run(macro(*host, "Wait"), {}));
    ASSERT_TRUE(waitFor([&] { return pending.has_value(); }));
    const int before = ticks;
    waitFor([] { return false; }, 300);
    EXPECT_GE(ticks - before, 10);
    EXPECT_EQ(host->pendingServices(), 1u);
    hikari::application::HostServiceReply reply;
    reply.integers = {42};
    (*pending)(reply);
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok);
    EXPECT_EQ(run.log, QStringList{"42"});
}

TEST_F(LuaHelper, CancelWhileAServiceWaitsWithdrawsItAndDropsTheLateAnswer)
{
    std::optional<LuaScriptHost::ServiceReply> pending;
    auto host = load(fixture("services.lua"),
                     [&](const hikari::application::HostServiceRequest &, LuaScriptHost::ServiceReply reply) {
                         pending = std::move(reply);
                     });
    int withdrawn = 0;
    QObject::connect(host.get(), &LuaScriptHost::servicesWithdrawn, [&] { ++withdrawn; });
    run = {};
    ASSERT_TRUE(host->run(macro(*host, "Wait"), {}));
    ASSERT_TRUE(waitFor([&] { return pending.has_value(); }));
    host->cancel();
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Cancelled);
    EXPECT_EQ(withdrawn, 1);
    EXPECT_EQ(host->pendingServices(), 0u);
    (*pending)({});
    EXPECT_EQ(host->state(), LuaScriptHost::State::Ready);
    FakeServices services;
    host->setServiceHandler(services.handler());
    ASSERT_TRUE(runMacro(*host, macro(*host, "Wait"), {}, run));
    EXPECT_EQ(run.log, QStringList{"0"});
}

TEST_F(LuaHelper, HelperLossWhileAServiceWaitsEndsTheRunAndDropsTheAnswer)
{
    std::optional<LuaScriptHost::ServiceReply> pending;
    auto host = load(fixture("services.lua"),
                     [&](const hikari::application::HostServiceRequest &, LuaScriptHost::ServiceReply reply) {
                         pending = std::move(reply);
                     });
    int withdrawn = 0;
    QObject::connect(host.get(), &LuaScriptHost::servicesWithdrawn, [&] { ++withdrawn; });
    run = {};
    ASSERT_TRUE(host->run(macro(*host, "Wait"), {}));
    ASSERT_TRUE(waitFor([&] { return pending.has_value(); }));
    const qint64 pid = host->processId();
    ASSERT_GT(pid, 0);
#ifdef _WIN32
    HANDLE process = OpenProcess(PROCESS_TERMINATE, FALSE, static_cast<DWORD>(pid));
    ASSERT_NE(process, nullptr);
    TerminateProcess(process, 9);
    CloseHandle(process);
#else
    ::kill(static_cast<pid_t>(pid), SIGKILL);
#endif
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::HelperLost);
    EXPECT_EQ(withdrawn, 1);
    (*pending)({});
    EXPECT_EQ(host->state(), LuaScriptHost::State::Unavailable);
}

TEST(LuaProtocol, HostServiceFramesRoundTripAndRejectMalformedOnes)
{
    using namespace hikari::application;
    HostServiceRequest request;
    request.service = HostService::OpenFiles;
    request.integers = {1, 0};
    request.strings = {"t", "/d", "f", "w"};
    request.style = {"Default"};
    const auto bytes = lua::encodeHostRequest(request);
    const auto decoded = lua::decodeHostRequest(bytes);
    ASSERT_TRUE(decoded);
    EXPECT_EQ(decoded->service, HostService::OpenFiles);
    EXPECT_EQ(decoded->integers, request.integers);
    EXPECT_EQ(decoded->strings, request.strings);
    EXPECT_EQ(decoded->style, request.style);
    EXPECT_FALSE(lua::decodeHostRequest({bytes.begin(), bytes.end() - 1}));
    auto longer = bytes;
    longer.push_back(std::byte{0});
    EXPECT_FALSE(lua::decodeHostRequest(longer));
    helper::Writer unknown;
    unknown.i32(kLastHostService + 1).i32(0).i32(0).i32(0);
    EXPECT_FALSE(lua::decodeHostRequest(unknown.take()));
    helper::Writer huge;
    huge.i32(static_cast<std::int32_t>(HostService::Keyframes)).i32(0x7fffffff);
    EXPECT_FALSE(lua::decodeHostRequest(huge.take()));

    HostServiceReply reply;
    reply.integers = {2, 1};
    reply.numbers = {1.5};
    reply.strings = {"x"};
    reply.pixels = {std::byte{1}, std::byte{2}};
    const auto replyBytes = lua::encodeHostReply(reply);
    const auto back = lua::decodeHostReply(replyBytes);
    ASSERT_TRUE(back);
    EXPECT_EQ(back->integers, reply.integers);
    EXPECT_EQ(back->numbers, reply.numbers);
    EXPECT_EQ(back->strings, reply.strings);
    EXPECT_EQ(back->pixels, reply.pixels);
    EXPECT_FALSE(lua::decodeHostReply({replyBytes.begin(), replyBytes.end() - 1}));
    helper::Writer status;
    status.i32(7).i32(0).i32(0).i32(0).bytes({});
    EXPECT_FALSE(lua::decodeHostReply(status.take()));
}

TEST_F(LuaHelper, NativePreloadsMatchTheLegacyModules)
{
    QTemporaryDir temp;
    ASSERT_TRUE(temp.isValid());
    auto host = load(fixture("natives.lua"),
                     [&](const hikari::application::HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
                         hikari::application::HostServiceReply out;
                         if (r.service == hikari::application::HostService::DecodePath)
                             out.strings = {temp.path().toStdString()};
                         reply(out);
                     });
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    const auto logOf = [&](const char *name) {
        EXPECT_TRUE(runToEnd(*host, name)) << name;
        EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Ok) << name << ": " << run.message.toStdString();
        return run.log;
    };
    EXPECT_EQ(logOf("Regex"), (QStringList{"Hello World,Hello,World,1,5", "a#b#c#", "a#b#c333", "true", "4",
                                           "false,true"}));
    EXPECT_EQ(logOf("RegexTraced"), (QStringList{"0"}));
    EXPECT_EQ(logOf("Unicode"), (QStringList{QStringLiteral("STRASSE,àéî,strasse"), "3,26085"}));
    EXPECT_EQ(logOf("Graphemes"), (QStringList{QStringLiteral("กิ|น|น้ำ,e\u0301|a,"),
                                               QStringLiteral("👨‍👩‍👧|!,🇹🇭|🇯🇵|🇹"), "1 2 1,1 1,3 2", "1"}));
    EXPECT_EQ(logOf("GraphemesFallback"),
              (QStringList{QStringLiteral("true,กิ|น|น้ำ,e\u0301|a"), QStringLiteral("👨‍👩‍👧|!,3 2")}));
    EXPECT_EQ(logOf("Lpeg"), (QStringList{"4,0.10"}));
    EXPECT_EQ(logOf("Luabins"), (QStringList{"true,1,two,3"}));
    EXPECT_EQ(logOf("Lfs"), (QStringList{"true", "directory,nil", "true", "file,0,nil", "a.txt", "nil,nil",
                                         "2,nil,string", "true,function", "true"}));
    EXPECT_EQ(logOf("Util"), (QStringList{"true,true,true,true,1"}));
}

TEST_F(LuaHelper, MoonScriptMacrosLoadAndMapErrorLines)
{
    auto host = load(fixture("moon-macro.moon"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    EXPECT_EQ(host->info().name, "Moon");
    ASSERT_TRUE(runToEnd(*host, "Moon"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, QStringList{"moon ran 2,4,6"});
    ASSERT_TRUE(runToEnd(*host, "Moon error"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Failed);
    EXPECT_TRUE(run.message.contains("moon failure")) << run.message.toStdString();
    EXPECT_TRUE(run.message.contains(QStringLiteral("File \"%1\", line 7").arg(fixture("moon-macro.moon"))))
        << run.message.toStdString();
}

QByteArray readAll(const QString &path)
{
    QFile f(path);
    return f.open(QIODevice::ReadOnly) ? f.readAll() : QByteArray();
}

void writeAll(const QString &path, const QByteArray &bytes)
{
    QFile f(path);
    ASSERT_TRUE(f.open(QIODevice::WriteOnly | QIODevice::Truncate));
    f.write(bytes);
}

QStringList cacheEntries(const QString &dir)
{
    return QDir(dir).entryList(QDir::Files);
}

TEST_F(LuaHelper, MoonScriptLoadsFromTheCompileCacheAndKeepsItsErrorLines)
{
    QTemporaryDir cache;
    ASSERT_TRUE(cache.isValid());
    compileCache = cache.path();
    {
        auto host = load(fixture("moon-macro.moon"));
        ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    }
    const QStringList entries = cacheEntries(cache.path());
    ASSERT_EQ(entries.size(), 1) << entries.join(' ').toStdString();
    const QString entry = cache.filePath(entries[0]);
    QByteArray bytes = readAll(entry);
    const qsizetype code = bytes.lastIndexOf("moon ran ");
    ASSERT_GT(code, bytes.indexOf("moon ran ")) << "the source, then the compiled Lua";
    bytes.replace(code, 9, "from hit ");
    writeAll(entry, bytes);

    auto host = load(fixture("moon-macro.moon"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    ASSERT_TRUE(runToEnd(*host, "Moon"));
    EXPECT_EQ(run.log, QStringList{"from hit 2,4,6"}) << "the cached Lua ran, not a new compile";
    ASSERT_TRUE(runToEnd(*host, "Moon error"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Failed);
    EXPECT_TRUE(run.message.contains(QStringLiteral("File \"%1\", line 7").arg(fixture("moon-macro.moon"))))
        << run.message.toStdString();
}

TEST_F(LuaHelper, AChangedSourceOrCompilerMissesTheCompileCache)
{
    QTemporaryDir cache, work, compiler;
    ASSERT_TRUE(cache.isValid() && work.isValid() && compiler.isValid());
    compileCache = cache.path();
    const QString script = work.filePath(QStringLiteral("moon-macro.moon"));
    const QByteArray source = readAll(fixture("moon-macro.moon"));
    writeAll(script, source);
    const auto ranAfterTampering = [&](const QString &include) {
        for (const QString &name : cacheEntries(cache.path())) {
            QByteArray bytes = readAll(cache.filePath(name));
            const qsizetype code = bytes.lastIndexOf("moon ran ");
            if (code > bytes.indexOf("moon ran "))
                writeAll(cache.filePath(name), bytes.replace(code, 9, "from hit "));
        }
        auto host = load(script, {}, include);
        EXPECT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
        EXPECT_TRUE(runToEnd(*host, "Moon"));
        return run.log;
    };
    const QString include = QStringLiteral(HIKARI_LUA_INCLUDE);
    EXPECT_EQ(ranAfterTampering(include), QStringList{"moon ran 2,4,6"}) << "nothing cached yet";
    EXPECT_EQ(ranAfterTampering(include), QStringList{"from hit 2,4,6"});

    writeAll(script, source + "\n-- changed\n");
    EXPECT_EQ(ranAfterTampering(include), QStringList{"moon ran 2,4,6"}) << "a changed source";
    EXPECT_EQ(cacheEntries(cache.path()).size(), 1) << "the file's entry was replaced";

    writeAll(compiler.filePath(QStringLiteral("moonscript.lua")),
             readAll(include + QStringLiteral("/moonscript.lua")) + "\n-- another compiler\n");
    EXPECT_EQ(ranAfterTampering(compiler.path()), QStringList{"moon ran 2,4,6"}) << "a new compiler";
    EXPECT_EQ(cacheEntries(cache.path()).size(), 2);
}

// DependencyControl's first require runs an update check against live third-party feeds.
void disableDependencyControlUpdater(const QString &automationDir)
{
    QDir().mkpath(automationDir + QStringLiteral("/config"));
    QFile f(automationDir + QStringLiteral("/config/l0.DependencyControl.json"));
    ASSERT_TRUE(f.open(QIODevice::WriteOnly));
    f.write(R"({"config": {"updaterEnabled": false}})");
}

TEST_F(LuaHelper, BundledScriptsLoadUnchanged)
{
    QDir dir(QStringLiteral(HIKARI_AUTOLOAD_DIR));
    const QStringList files = dir.entryList({QStringLiteral("*.lua"), QStringLiteral("*.moon")}, QDir::Files, QDir::Name);
    ASSERT_FALSE(files.isEmpty());
    QJsonArray corpus;
    std::map<QString, std::pair<LuaScriptHost::State, QStringList>> results;
    QTemporaryDir app;
    ASSERT_TRUE(app.isValid());
    const QString automation = app.filePath(QStringLiteral("Automation"));
    for (const char *sub : {"log", "autosave", "temp"})
        QDir().mkpath(automation + QLatin1Char('/') + QLatin1String(sub));
    disableDependencyControlUpdater(automation);
    hikari::application::AutomationPathContext paths;
    paths.automationDir = automation.toStdString();
    paths.dictionaryDir = app.filePath(QStringLiteral("Dictionary")).toStdString();
#ifdef _WIN32
    paths.windows = true;
#endif
    const auto services = [&](const hikari::application::HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
        hikari::application::HostServiceReply out = hikari::application::HostServiceReply::unavailable();
        if (r.service == hikari::application::HostService::DecodePath) {
            out = {};
            out.strings = {hikari::application::decodeAutomationPath(r.strings.at(0), paths)};
        }
        reply(out);
    };
    for (const QString &file : files) {
        auto host = load(dir.filePath(file), services);
        QStringList macros;
        for (const auto &m : host->info().macros)
            macros << QString::fromStdString(m.name);
        const QString error = host->lastError();
        results[file] = {host->state(), macros};
        corpus.append(QJsonObject{{QStringLiteral("script"), file},
                                  {QStringLiteral("loaded"), host->state() == LuaScriptHost::State::Ready},
                                  {QStringLiteral("name"), QString::fromStdString(host->info().name)},
                                  {QStringLiteral("macros"), QJsonArray::fromStringList(macros)},
                                  {QStringLiteral("error"), error}});
        std::fprintf(stderr, "corpus %s: %s %s\n", qPrintable(file),
                     host->state() == LuaScriptHost::State::Ready ? "loaded" : "failed",
                     qPrintable(host->state() == LuaScriptHost::State::Ready ? macros.join(QStringLiteral(" | "))
                                                                             : error.section(QLatin1Char('\n'), 0, 2)));
    }
    QDir().mkpath(QStringLiteral(HIKARI_TEST_ARTIFACT_DIR));
    QFile out(QStringLiteral(HIKARI_TEST_ARTIFACT_DIR "/automation-corpus.json"));
    ASSERT_TRUE(out.open(QIODevice::WriteOnly));
    out.write(QJsonDocument(corpus).toJson());
    for (const char *firstParty : {"macro-1-edgeblur.lua", "macro-2-mkfullwitdh.lua", "strip-tags.lua",
                                   "cleantags-autoload.lua", "karaoke-auto-leadin.lua",
                                   "select-overlaps.moon", "BezierToText.lua", "gradient-factory.lua",
                                   "skew gradient.lua", "fsp-to-pos.lua", "a-mo.Aegisub-Motion.moon",
                                   "l0.DependencyControl.Toolbox.moon"}) {
        const auto it = results.find(QString::fromLatin1(firstParty));
        ASSERT_NE(it, results.end()) << firstParty;
        EXPECT_EQ(it->second.first, LuaScriptHost::State::Ready) << firstParty;
        EXPECT_FALSE(it->second.second.isEmpty()) << firstParty;
    }
}

TEST_F(LuaHelper, AssFoundationDefaultsBelongToTheirLineAndDocument)
{
    QTemporaryDir work;
    ASSERT_TRUE(work.isValid());
    const QString automation = work.filePath(QStringLiteral("Automation"));
    for (const char *sub : {"log", "autosave", "temp"})
        QDir().mkpath(automation + QLatin1Char('/') + QLatin1String(sub));
    disableDependencyControlUpdater(automation);
    hikari::application::AutomationPathContext paths;
    paths.automationDir = automation.toStdString();
#ifdef _WIN32
    paths.windows = true;
#endif
    auto host = load(fixture("assf-default-tags.lua"),
                     [&](const hikari::application::HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
                         if (r.service != hikari::application::HostService::DecodePath)
                             return reply(hikari::application::HostServiceReply::unavailable());
                         hikari::application::HostServiceReply out;
                         out.strings = {hikari::application::decodeAutomationPath(r.strings.at(0), paths)};
                         reply(out);
                     });
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    const std::string_view styles = kMacroScript.substr(kMacroScript.find("[V4+ Styles]"));
    const std::string stylesAndFormat(styles.substr(0, styles.find("Dialogue:")));
    const auto defaults = [&](int resX, int resY) {
        const std::string script = "[Script Info]\nScriptType: v4.00+\nPlayResX: " + std::to_string(resX) +
                                   "\nPlayResY: " + std::to_string(resY) + "\n\n" + stylesAndFormat +
                                   "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n"
                                   "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,100,,two\n"
                                   "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{\\an7}three\n";
        std::vector<std::byte> bytes(script.size());
        std::memcpy(bytes.data(), script.data(), bytes.size());
        hikari::application::EditSession session(hikari::core::loadAss(bytes).document);
        const hikari::core::LineId l1{1}, l2{2}, l3{3};
        session.setSelection(hikari::application::Selection{l1, {l1, l2, l3}});
        const auto snapshot = hikari::application::snapshotForMacro(session);
        run = {};
        EXPECT_TRUE(host->run(macro(*host, "Defaults"), *snapshot));
        EXPECT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
        EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
        QStringList byLine = run.log;
        byLine.sort();
        return byLine;
    };
    EXPECT_EQ(defaults(1280, 720),
              (QStringList{"one 640,710 clip 1280,720", "three 10,10 clip 1280,720", "two 640,620 clip 1280,720"}));
    EXPECT_EQ(defaults(640, 360), (QStringList{"one 320,350 clip 640,360", "three 10,10 clip 640,360", "two 320,260 clip 640,360"}))
        << "another Document, in the same helper";
}

TEST_F(LuaHelper, DependencyControlLoadsWhileTheScriptLoads)
{
    QTemporaryDir work;
    ASSERT_TRUE(work.isValid());
    const QString automation = work.filePath(QStringLiteral("Automation"));
    for (const char *sub : {"log", "autosave", "temp"})
        QDir().mkpath(automation + QLatin1Char('/') + QLatin1String(sub));
    disableDependencyControlUpdater(automation);
    hikari::application::AutomationPathContext paths;
    paths.automationDir = automation.toStdString();
#ifdef _WIN32
    paths.windows = true;
#endif
    QTemporaryDir cache;
    ASSERT_TRUE(cache.isValid());
    compileCache = cache.path();
    int compiledOnFirstPass = 0;
    const auto loadWithPaths = [&](int *decodedCount) {
        return load(fixture("depctrl-load.lua"),
                    [&, decodedCount](const hikari::application::HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
                        if (r.service != hikari::application::HostService::DecodePath)
                            return reply(hikari::application::HostServiceReply::unavailable());
                        if (decodedCount)
                            ++(*decodedCount);
                        hikari::application::HostServiceReply out;
                        out.strings = {hikari::application::decodeAutomationPath(r.strings.at(0), paths)};
                        reply(out);
                    });
    };
    for (int pass = 0; pass < 2; ++pass) {
        const char *label = pass == 0 ? "compiling" : "from the compile cache";
        int decodedWhileLoading = 0;
        auto host = loadWithPaths(&decodedWhileLoading);
        ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << label << ": " << host->lastError().toStdString();
        EXPECT_GT(decodedWhileLoading, 0) << label;
        ASSERT_TRUE(runToEnd(*host, "Show")) << label;
        EXPECT_EQ(run.log, QStringList{"true,table,"}) << label;
        if (pass == 0) {
            compiledOnFirstPass = host->info().moonCompiled;
            EXPECT_GT(compiledOnFirstPass, 0);
            EXPECT_EQ(host->info().moonCacheHits, 0);
        } else {
            EXPECT_EQ(host->info().moonCompiled, 0);
            EXPECT_EQ(host->info().moonCacheHits, compiledOnFirstPass);
        }
    }
    const QStringList entries = cacheEntries(cache.path());
    EXPECT_EQ(entries.size(), compiledOnFirstPass);
    ASSERT_FALSE(entries.isEmpty());
    ASSERT_TRUE(QFile::remove(cache.filePath(entries.first())));
    auto reloaded = loadWithPaths(nullptr);
    ASSERT_EQ(reloaded->state(), LuaScriptHost::State::Ready) << reloaded->lastError().toStdString();
    EXPECT_EQ(reloaded->info().moonCompiled, 1);
    EXPECT_EQ(reloaded->info().moonCacheHits, compiledOnFirstPass - 1);
}

TEST_F(LuaHelper, DependencyControlConfigSuitsOldScriptsAndOtherWriters)
{
    QTemporaryDir work;
    ASSERT_TRUE(work.isValid());
    const QString automation = work.filePath(QStringLiteral("Automation"));
    for (const char *sub : {"log", "autosave", "temp"})
        QDir().mkpath(automation + QLatin1Char('/') + QLatin1String(sub));
    disableDependencyControlUpdater(automation);
    hikari::application::AutomationPathContext paths;
    paths.automationDir = automation.toStdString();
#ifdef _WIN32
    paths.windows = true;
#endif
    auto host = load(fixture("depctrl-config.lua"),
                     [&](const hikari::application::HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
                         if (r.service != hikari::application::HostService::DecodePath)
                             return reply(hikari::application::HostServiceReply::unavailable());
                         hikari::application::HostServiceReply out;
                         out.strings = {hikari::application::decodeAutomationPath(r.strings.at(0), paths)};
                         reply(out);
                     });
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    ASSERT_TRUE(runToEnd(*host, "Show"));
    EXPECT_EQ(run.log, QStringList{"true,false"});
    ASSERT_TRUE(runToEnd(*host, "Writers"));
    EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, QStringList{"3,1"});
    ASSERT_TRUE(runToEnd(*host, "Migrate"));
    EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, QStringList{"true,1,test-2"});
    ASSERT_TRUE(runToEnd(*host, "Empty"));
    EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, QStringList{"1,false"});
}

TEST_F(LuaHelper, DependencyControlFindsTheShippedModules)
{
    QTemporaryDir work;
    ASSERT_TRUE(work.isValid());
    const QString shipped = QDir(QStringLiteral(HIKARI_LUA_INCLUDE "/../..")).absolutePath();
    const QString user = work.filePath(QStringLiteral("Automation"));
    hikari::application::AutomationPathContext paths;
    paths.automationDir = shipped.toStdString();
    paths.userAutomationDir = user.toStdString();
#ifdef _WIN32
    paths.windows = true;
#endif
    const auto folders = hikari::application::automationFolders(paths.automationDir, paths.userAutomationDir,
                                                                 paths.windows);
    for (const auto &dir : folders.made)
        QDir().mkpath(QDir::fromNativeSeparators(QString::fromStdString(dir)));
    QStringList include;
    for (const auto &dir : folders.include)
        include << QString::fromStdString(dir);
    disableDependencyControlUpdater(user);
    const auto services = [&](const hikari::application::HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
        if (r.service != hikari::application::HostService::DecodePath)
            return reply(hikari::application::HostServiceReply::unavailable());
        hikari::application::HostServiceReply out;
        out.strings = {hikari::application::decodeAutomationPath(r.strings.at(0), paths)};
        reply(out);
    };
    auto host = load(fixture("depctrl-entry.lua"), services, include.join(QLatin1Char('\n')));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    const auto found = [&] {
        EXPECT_TRUE(runToEnd(*host, "Find"));
        EXPECT_EQ(run.log.size(), 1);
        const QString line = run.log.value(0);
        const qsizetype comma = line.indexOf(QLatin1Char(','));
        return std::pair{line.left(comma).toStdString(),
                         QDir::cleanPath(QDir::fromNativeSeparators(line.mid(comma + 1))).toStdString()};
    };
    EXPECT_EQ(found(), std::pair(std::string("false"),
                                 (shipped + QStringLiteral("/automation/Include/l0/Functional.moon")).toStdString()));
    const QString copy = user + QStringLiteral("/automation/include/l0/Functional.moon");
    ASSERT_TRUE(QDir().mkpath(QFileInfo(copy).absolutePath()));
    ASSERT_TRUE(QFile::copy(shipped + QStringLiteral("/automation/Include/l0/Functional.moon"), copy));
    EXPECT_EQ(found(), std::pair(std::string("true"), copy.toStdString()));
}

class FeedServer : public QObject {
public:
    FeedServer()
    {
        m_server.listen(QHostAddress::LocalHost);
        connect(&m_server, &QTcpServer::newConnection, this, [this] {
            while (QTcpSocket *socket = m_server.nextPendingConnection()) {
                connect(socket, &QTcpSocket::readyRead, this, [this, socket] { answer(socket); });
                connect(socket, &QTcpSocket::disconnected, socket, &QObject::deleteLater);
            }
        });
    }

    bool listening() const { return m_server.isListening(); }
    QString url(const QString &path) const
    {
        return QStringLiteral("http://127.0.0.1:%1%2").arg(m_server.serverPort()).arg(path);
    }

    std::map<QString, QByteArray> files;

private:
    void answer(QTcpSocket *socket)
    {
        const QByteArray request = socket->property("request").toByteArray() + socket->readAll();
        socket->setProperty("request", request);
        if (!request.contains("\r\n\r\n"))
            return;
        const auto it = files.find(QString::fromLatin1(request.split(' ').value(1)));
        const QByteArray body = it == files.end() ? QByteArray("not found") : it->second;
        socket->write(QByteArray(it == files.end() ? "HTTP/1.1 404 Not Found" : "HTTP/1.1 200 OK") +
                      "\r\nContent-Length: " + QByteArray::number(body.size()) + "\r\nConnection: close\r\n\r\n" +
                      body);
        socket->disconnectFromHost();
    }

    QTcpServer m_server;
};

TEST_F(LuaHelper, DependencyControlInstallsAndUpdatesFromAFeed)
{
    FeedServer server;
    ASSERT_TRUE(server.listening());
    const QString feed = server.url(QStringLiteral("/feed.json"));
    const auto module = [&](const QString &version) {
        return QStringLiteral("local DepCtrl = require(\"l0.DependencyControl\")\n"
                              "local version = DepCtrl{name = \"Greeter\", version = \"%1\", "
                              "moduleName = \"test.Greeter\", feed = \"%2\"}\n"
                              "return version:register({version = version, greet = function() "
                              "return \"hello %1\" end})\n")
            .arg(version, feed)
            .toUtf8();
    };
    const QString other = server.url(QStringLiteral("/other.json"));
    const auto publish = [&](const QString &version, const QString &feedPath = QStringLiteral("/feed.json")) {
        const QString path = QStringLiteral("/Greeter-%1.lua").arg(version);
        server.files[path] = module(version);
        const QJsonObject file{
            {QStringLiteral("name"), QStringLiteral(".lua")},
            {QStringLiteral("url"), server.url(path)},
            {QStringLiteral("sha1"), QString::fromLatin1(QCryptographicHash::hash(module(version),
                                                                                  QCryptographicHash::Sha1)
                                                             .toHex())}};
        const QJsonObject channel{{QStringLiteral("version"), version},
                                  {QStringLiteral("released"), QStringLiteral("2026-10-27")},
                                  {QStringLiteral("default"), true},
                                  {QStringLiteral("files"), QJsonArray{file}}};
        const QJsonObject greeter{{QStringLiteral("name"), QStringLiteral("Greeter")},
                                  {QStringLiteral("author"), QStringLiteral("test")},
                                  {QStringLiteral("channels"), QJsonObject{{QStringLiteral("stable"), channel}}}};
        server.files[feedPath] =
            QJsonDocument(QJsonObject{{QStringLiteral("dependencyControlFeedFormatVersion"), QStringLiteral("0.4.0")},
                                      {QStringLiteral("name"), QStringLiteral("test feed")},
                                      {QStringLiteral("modules"),
                                       QJsonObject{{QStringLiteral("test.Greeter"), greeter}}}})
                .toJson();
    };

    QTemporaryDir work;
    ASSERT_TRUE(work.isValid());
    const QString shipped = QDir(QStringLiteral(HIKARI_LUA_INCLUDE "/../..")).absolutePath();
    const QString user = work.filePath(QStringLiteral("Automation"));
    hikari::application::AutomationPathContext paths;
    paths.automationDir = shipped.toStdString();
    paths.userAutomationDir = user.toStdString();
#ifdef _WIN32
    paths.windows = true;
#endif
    const auto folders = hikari::application::automationFolders(paths.automationDir, paths.userAutomationDir,
                                                                 paths.windows);
    for (const auto &dir : folders.made)
        QDir().mkpath(QDir::fromNativeSeparators(QString::fromStdString(dir)));
    QStringList include;
    for (const auto &dir : folders.include)
        include << QString::fromStdString(dir);
    // DependencyControl refuses loopback feeds unless private hosts are allowed, and asks before an untrusted feed.
    QDir().mkpath(user + QStringLiteral("/config"));
    QFile config(user + QStringLiteral("/config/l0.DependencyControl.json"));
    ASSERT_TRUE(config.open(QIODevice::WriteOnly));
    config.write(QJsonDocument(
                     QJsonObject{{QStringLiteral("config"),
                                  QJsonObject{{QStringLiteral("updates"),
                                               QJsonObject{{QStringLiteral("mode"), QStringLiteral("dependency-resolution")},
                                                           {QStringLiteral("blockPrivateHosts"), false}}},
                                              {QStringLiteral("feeds"),
                                               QJsonObject{{QStringLiteral("trustedFeeds"), QJsonArray{feed, other}},
                                                           {QStringLiteral("cacheMaxAge"), 0},
                                                           {QStringLiteral("feedFetchTimeout"), 5}}}}}})
                     .toJson());
    config.close();
    qputenv("HIKARI_TEST_FEED", feed.toUtf8());
    qputenv("HIKARI_TEST_VERSION", "1.1.0");

    const auto services = [&](const hikari::application::HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
        if (r.service != hikari::application::HostService::DecodePath)
            return reply(hikari::application::HostServiceReply::unavailable());
        hikari::application::HostServiceReply out;
        out.strings = {hikari::application::decodeAutomationPath(r.strings.at(0), paths)};
        reply(out);
    };
    // DependencyControl -16: an untrusted feed's install, declined.
    publish(QStringLiteral("1.0.0"), QStringLiteral("/other.json"));
    qputenv("HIKARI_TEST_FEED", server.url(QStringLiteral("/gone.json")).toUtf8());
    qputenv("HIKARI_TEST_ADD_FEED", other.toUtf8());
    auto host = load(fixture("depctrl-feed.lua"), services, include.join(QLatin1Char('\n')));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    std::string asked;
    host->setDialogHandler([&](const DialogRequest &request, LuaScriptHost::DialogReply reply) {
        asked = request.controls.empty() ? std::string() : request.controls.front().label;
        auto result = hikari::application::initialDialogResult(request);
        result.pressed = -1;
        reply(result);
    });
    ASSERT_TRUE(runToEnd(*host, "Install", 60'000));
    EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_NE(asked.find(other.toStdString()), std::string::npos) << asked;
    ASSERT_FALSE(run.log.isEmpty());
    EXPECT_TRUE(run.log.last().startsWith(QStringLiteral("-16,"))) << run.log.join(QLatin1Char('\n')).toStdString();
    EXPECT_FALSE(QFile::exists(user + QStringLiteral("/automation/include/test/Greeter.lua")));
    server.files.erase(QStringLiteral("/other.json"));

    qputenv("HIKARI_TEST_FEED", feed.toUtf8());
    qunsetenv("HIKARI_TEST_ADD_FEED");
    publish(QStringLiteral("1.0.0"));
    host = load(fixture("depctrl-feed.lua"), services, include.join(QLatin1Char('\n')));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    ASSERT_TRUE(runToEnd(*host, "Install", 60'000));
    EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_FALSE(run.log.isEmpty());
    EXPECT_EQ(run.log.last(), QStringLiteral("1,1.0.0")) << run.log.join(QLatin1Char('\n')).toStdString();
    QFile installed(user + QStringLiteral("/automation/include/test/Greeter.lua"));
    ASSERT_TRUE(installed.open(QIODevice::ReadOnly));
    EXPECT_EQ(installed.readAll(), module(QStringLiteral("1.0.0")));
    installed.close();
    ASSERT_TRUE(runToEnd(*host, "Direct", 60'000));
    EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log.value(run.log.size() - 1), QStringLiteral("test feed")) << run.log.join(QLatin1Char('\n')).toStdString();

    publish(QStringLiteral("1.1.0"));
    ASSERT_TRUE(runToEnd(*host, "Update", 60'000));
    EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_FALSE(run.log.isEmpty());
    EXPECT_EQ(run.log.last(), QStringLiteral("1,1.1.0,hello 1.1.0")) << run.log.join(QLatin1Char('\n')).toStdString();
    ASSERT_TRUE(installed.open(QIODevice::ReadOnly));
    EXPECT_EQ(installed.readAll(), module(QStringLiteral("1.1.0")));
    installed.close();

    // DependencyControl -6: no suitable package.
    server.files.erase(QStringLiteral("/feed.json"));
    publish(QStringLiteral("1.2.0"), QStringLiteral("/other.json"));
    qputenv("HIKARI_TEST_ADD_FEED", other.toUtf8());
    qputenv("HIKARI_TEST_VERSION", "1.2.0");
    host = load(fixture("depctrl-feed.lua"), services, include.join(QLatin1Char('\n')));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    ASSERT_TRUE(runToEnd(*host, "Update", 60'000));
    EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_FALSE(run.log.isEmpty());
    EXPECT_TRUE(run.log.last().startsWith(QStringLiteral("-6,")) &&
                run.log.last().endsWith(QStringLiteral(",hello 1.1.0")))
        << run.log.join(QLatin1Char('\n')).toStdString();
    ASSERT_TRUE(installed.open(QIODevice::ReadOnly));
    EXPECT_EQ(installed.readAll(), module(QStringLiteral("1.1.0")));
    qunsetenv("HIKARI_TEST_FEED");
    qunsetenv("HIKARI_TEST_VERSION");
    qunsetenv("HIKARI_TEST_ADD_FEED");
}

// LibLyger and DependencyControl need Lua 5.2's table.pack and __ipairs; MoonScript's continue needs break anywhere.
TEST_F(LuaHelper, LuaJitBuildMatchesTheLegacyPlatform)
{
    auto host = load(fixture("luajit-build.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    ASSERT_TRUE(runToEnd(*host, "Show"));
    EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.log, QStringList{"function,true,true,false,true"});
}

TEST_F(LuaHelper, CaptureProbeCorpusRunsInThisHost)
{
    QDir dir(QStringLiteral(HIKARI_AUTOLOAD_DIR));
    const QStringList files = dir.entryList({QStringLiteral("*.lua"), QStringLiteral("*.moon")}, QDir::Files, QDir::Name);
    ASSERT_FALSE(files.isEmpty());
    QTemporaryDir work;
    ASSERT_TRUE(work.isValid());
    const QString list = work.filePath(QStringLiteral("corpus.txt"));
    const QString output = work.filePath(QStringLiteral("capture.jsonl"));
    {
        QFile f(list);
        ASSERT_TRUE(f.open(QIODevice::WriteOnly));
        for (const QString &file : files)
            f.write((dir.filePath(file) + QLatin1Char('\n')).toUtf8());
    }
    qputenv("HIKARI_CAPTURE_OUT", output.toLocal8Bit());
    qputenv("HIKARI_CAPTURE_CORPUS", list.toLocal8Bit());
    qputenv("HIKARI_CAPTURE_AT_LOAD", "1");
    const QString automation = work.filePath(QStringLiteral("Automation"));
    for (const char *sub : {"log", "autosave", "temp"})
        QDir().mkpath(automation + QLatin1Char('/') + QLatin1String(sub));
    disableDependencyControlUpdater(automation);
    hikari::application::AutomationPathContext paths;
    paths.automationDir = automation.toStdString();
    paths.dictionaryDir = work.filePath(QStringLiteral("Dictionary")).toStdString();
#ifdef _WIN32
    paths.windows = true;
#endif
    auto host = load(QStringLiteral(HIKARI_CAPTURE_PROBE),
                     [&](const hikari::application::HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
                         hikari::application::HostServiceReply out = hikari::application::HostServiceReply::unavailable();
                         if (r.service == hikari::application::HostService::DecodePath) {
                             out = {};
                             out.strings = {hikari::application::decodeAutomationPath(r.strings.at(0), paths)};
                         }
                         reply(out);
                     });
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    ASSERT_TRUE(runToEnd(*host, "Capture 10 corpus"));
    EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    qunsetenv("HIKARI_CAPTURE_OUT");
    qunsetenv("HIKARI_CAPTURE_CORPUS");
    qunsetenv("HIKARI_CAPTURE_AT_LOAD");
    QFile f(output);
    ASSERT_TRUE(f.open(QIODevice::ReadOnly));
    const QByteArray atLoad = f.readLine(), inMacro = f.readLine();
    QDir().mkpath(QStringLiteral(HIKARI_TEST_ARTIFACT_DIR));
    for (const auto &[line, name] : {std::pair{atLoad, "automation-capture-corpus.json"},
                                     std::pair{inMacro, "automation-capture-corpus-macro.json"}}) {
        const QJsonObject record = QJsonDocument::fromJson(line).object();
        ASSERT_EQ(record.value(QStringLiteral("case")).toString(), QStringLiteral("corpus")) << line.toStdString();
        ASSERT_FALSE(record.contains(QStringLiteral("error"))) << line.toStdString();
        QFile artifact(QStringLiteral(HIKARI_TEST_ARTIFACT_DIR "/") + QLatin1String(name));
        ASSERT_TRUE(artifact.open(QIODevice::WriteOnly));
        artifact.write(QJsonDocument(record).toJson());
    }
    const QJsonObject result = QJsonDocument::fromJson(inMacro).object();
    const QJsonArray scripts = result.value(QStringLiteral("scripts")).toArray();
    EXPECT_EQ(scripts.size(), files.size());
    for (const auto &value : scripts) {
        const QJsonObject script = value.toObject();
        const std::string file = script.value(QStringLiteral("file")).toString().toStdString();
        EXPECT_TRUE(script.value(QStringLiteral("loaded")).toBool())
            << file << ": " << script.value(QStringLiteral("error")).toString().toStdString();
        EXPECT_FALSE(script.value(QStringLiteral("registrations")).toArray().isEmpty()) << file;
    }
    EXPECT_TRUE(QJsonDocument::fromJson(atLoad).object().value(QStringLiteral("modules")).toObject().value(
        QStringLiteral("l0.DependencyControl")).toObject().value(QStringLiteral("ok")).toBool())
        << atLoad.toStdString();
    for (const char *module : {"aegisub.re", "aegisub.unicode", "lfs", "lpeg", "luabins", "ffi"})
        EXPECT_TRUE(result.value(QStringLiteral("modules")).toObject().value(QLatin1String(module)).toObject().value(
            QStringLiteral("ok")).toBool())
            << module;
}

}

TEST_F(LuaHelper, SharedIncludesAreSearchedInOrder)
{
    QTemporaryDir user, scripts;
    ASSERT_TRUE(user.isValid() && scripts.isValid());
    const auto write = [](const QString &path, const QByteArray &text) {
        QDir().mkpath(QFileInfo(path).absolutePath());
        QFile file(path);
        ASSERT_TRUE(file.open(QIODevice::WriteOnly));
        file.write(text);
    };
    const QString upper = user.filePath(QStringLiteral("automation/Include"));
    const QString lower = user.filePath(QStringLiteral("automation/include"));
    write(upper + QStringLiteral("/json.lua"), "return { who = 'user' }\n");
    write(lower + QStringLiteral("/depctrl_module.lua"), "return { who = 'depctrl' }\n");
    write(upper + QStringLiteral("/user-include.lua"), "INCLUDED = 'user include'\n");
    const QString script = scripts.filePath(QStringLiteral("includes.lua"));
    write(script, "include('user-include.lua')\n"
                  "script_name = require('json').who .. ',' .. require('depctrl_module').who\n"
                  "script_description = INCLUDED .. ',' .. type(require('moonscript'))\n");
    LuaScriptHost host(QStringLiteral(HIKARI_LUA_HELPER), script,
                       QStringList{upper, lower, QStringLiteral(HIKARI_LUA_INCLUDE)}.join(QLatin1Char('\n')));
    host.load();
    ASSERT_TRUE(waitFor([&] { return host.state() != LuaScriptHost::State::Loading; }));
    ASSERT_EQ(host.state(), LuaScriptHost::State::Ready) << host.lastError().toStdString();
    EXPECT_EQ(host.info().name, "user,depctrl");
    EXPECT_EQ(host.info().description, "user include,table");
}

TEST_F(LuaHelper, IncludeAndRequireFailuresNameTheFile)
{
    QTemporaryDir scripts, include;
    ASSERT_TRUE(scripts.isValid() && include.isValid());
    const auto write = [](const QString &path, const QByteArray &text) {
        QFile file(path);
        ASSERT_TRUE(file.open(QIODevice::WriteOnly));
        file.write(text);
    };
    write(scripts.filePath(QStringLiteral("broken.lua")), "local = 1\n");
    write(scripts.filePath(QStringLiteral("raises.lua")), "error('boom')\n");
    write(scripts.filePath(QStringLiteral("cancels.lua")), "aegisub.cancel()\n");
    write(include.filePath(QStringLiteral("brokenmod.lua")), "local = 1\n");
    const QString script = scripts.filePath(QStringLiteral("includes.lua"));
    write(script, "script_name = 'Includes'\n"
                  "aegisub.register_macro('Broken include', '', function() include('broken.lua') end)\n"
                  "aegisub.register_macro('Raising include', '', function() include('raises.lua') end)\n"
                  "aegisub.register_macro('Cancelling include', '', function() include('cancels.lua') end)\n"
                  "aegisub.register_macro('Broken module', '', function() require('brokenmod') end)\n");
    auto host = load(script, {}, QStringList{include.path(), QStringLiteral(HIKARI_LUA_INCLUDE)}.join(QLatin1Char('\n')));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();

    ASSERT_TRUE(runToEnd(*host, "Broken include"));
    EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Failed);
    EXPECT_TRUE(run.message.contains(QStringLiteral("Error loading Lua include \"broken.lua\":\n"))) << run.message.toStdString();
    EXPECT_TRUE(run.message.contains(QStringLiteral("'<name>' expected near '='"))) << run.message.toStdString();

    ASSERT_TRUE(runToEnd(*host, "Raising include"));
    EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Failed);
    EXPECT_TRUE(run.message.contains(QStringLiteral("Error running Lua include \"raises.lua\":\n"))) << run.message.toStdString();
    EXPECT_TRUE(run.message.contains(QStringLiteral("boom"))) << run.message.toStdString();

    ASSERT_TRUE(runToEnd(*host, "Cancelling include"));
    EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Cancelled) << run.message.toStdString();

    ASSERT_TRUE(runToEnd(*host, "Broken module"));
    EXPECT_EQ(run.outcome, LuaScriptHost::RunOutcome::Failed);
    EXPECT_TRUE(run.message.contains(QStringLiteral("Error loading Lua module \""))) << run.message.toStdString();
    EXPECT_TRUE(run.message.contains(QStringLiteral("brokenmod.lua\":\n"))) << run.message.toStdString();
}

TEST_F(LuaHelper, StockModulesLoadFromTheShippedInclude)
{
    QTemporaryDir user, scripts;
    ASSERT_TRUE(user.isValid() && scripts.isValid());
    const auto write = [](const QString &path, const QByteArray &text) {
        QDir().mkpath(QFileInfo(path).absolutePath());
        QFile file(path);
        ASSERT_TRUE(file.open(QIODevice::WriteOnly));
        file.write(text);
    };
    const QString include = user.filePath(QStringLiteral("automation/Include"));
    write(include + QStringLiteral("/karaskel.lua"), "PLANTED = (PLANTED or '') .. 'karaskel'\n");
    write(include + QStringLiteral("/aegisub/util.moon"), "export PLANTED = (PLANTED or '') .. 'util'\n{}\n");
    write(include + QStringLiteral("/Yutils.lua"), "return { who = 'user Yutils' }\n");
    write(include + QStringLiteral("/a-mo/Line.lua"), "return { who = 'user a-mo' }\n");
    write(include + QStringLiteral("/brand_new.lua"), "return { who = 'new module' }\n");
    write(scripts.filePath(QStringLiteral("moonscript.lua")),
          "PLANTED = (PLANTED or '') .. 'moonscript'\nreturn { loadstring = function() return nil, 'planted' end }\n");
    const QString script = scripts.filePath(QStringLiteral("stock.lua"));
    write(script, "include('karaskel.lua')\n"
                  "local util = require('aegisub.util')\n"
                  "script_name = tostring(PLANTED) .. ',' .. type(karaskel.collect_head) .. ',' .. type(util.copy)\n"
                  "script_description = require('Yutils').who .. ',' .. require('a-mo.Line').who .. ',' ..\n"
                  "    require('brand_new').who\n");
    LuaScriptHost host(QStringLiteral(HIKARI_LUA_HELPER), script,
                       QStringList{include, QStringLiteral(HIKARI_LUA_INCLUDE)}.join(QLatin1Char('\n')));
    host.load();
    ASSERT_TRUE(waitFor([&] { return host.state() != LuaScriptHost::State::Loading; }));
    ASSERT_EQ(host.state(), LuaScriptHost::State::Ready) << host.lastError().toStdString();
    EXPECT_EQ(host.info().name, "nil,function,function");
    EXPECT_EQ(host.info().description, "user Yutils,user a-mo,new module");
}

namespace {

hikari::core::Document bigDocument(std::size_t lines, std::size_t textSize)
{
    std::string text = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n"
                       "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    const std::string body(textSize, 'x');
    for (std::size_t i = 0; i < lines; ++i)
        text += "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,," + std::to_string(i) + body + "\n";
    std::vector<std::byte> bytes(text.size());
    std::memcpy(bytes.data(), text.data(), bytes.size());
    return hikari::core::loadAss(bytes).document;
}

}

TEST_F(LuaHelper, ScriptsSeeEachLinesRawTextUnchanged)
{
    using namespace hikari::application;
    auto doc = bigDocument(4, 3);
    const auto ids = [&] {
        std::vector<hikari::core::LineId> out;
        for (const auto *l : doc.lines())
            out.push_back(l->id);
        return out;
    }();
    ASSERT_TRUE(doc.editLine(ids[1], [](hikari::core::LineRecord &l) {
        l.bookmark = true;
        l.actor = u8"Bob";
    }));
    ASSERT_TRUE(doc.editLine(ids[2], [](hikari::core::LineRecord &l) { l.translation = u8"translated"; }));
    ASSERT_TRUE(doc.editLine(ids[3], [](hikari::core::LineRecord &l) {
        l.comment = true;
        l.visibility = hikari::core::LineVisibility::Hidden;
    }));
    const auto snapshot = macroSnapshotOf(doc, {});
    const auto bytes = hikari::backends::lua::encodeSnapshot(snapshot);
    hikari::backends::helper::Reader reader(bytes);
    const auto decoded = hikari::backends::lua::decodeSnapshot(reader, bytes.size());
    ASSERT_TRUE(decoded);
    ASSERT_EQ(decoded->dialogues.size(), snapshot.dialogues.size());
    for (std::size_t i = 0; i < snapshot.dialogues.size(); ++i)
        EXPECT_EQ(decoded->dialogues[i].raw, snapshot.dialogues[i].raw) << i;
    EXPECT_NE(snapshot.dialogues[1].raw.find("[bookmark]Bob"), std::string::npos);

    auto host = load(fixture("big-file.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    ASSERT_TRUE(runMacro(*host, macro(*host, "Raw"), snapshot, run));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    QStringList expected;
    for (const auto &d : snapshot.dialogues)
        expected << QString::fromStdString(d.raw + "\n");
    EXPECT_EQ(run.log.join(QString()), expected.join(QString()));
}

TEST_F(LuaHelper, EachLineCrossesOnce)
{
    using namespace hikari::application;
    const auto snapshot = macroSnapshotOf(bigDocument(1000, 300), {});
    std::size_t text = 0;
    for (const auto &d : snapshot.dialogues)
        text += d.text.size();
    EXPECT_LT(hikari::backends::lua::encodeSnapshot(snapshot).size(), text * 3 / 2);
}

TEST_F(LuaHelper, AMacroRunsOnADocumentPastTheOldSixteenMegabyteLimit)
{
    using namespace hikari::application;
    constexpr std::size_t kLines = 36'000;
    EditSession session(bigDocument(kLines, 300));
    const auto snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    std::size_t withRaw = hikari::backends::lua::encodeSnapshot(*snapshot).size();
    for (const auto &d : snapshot->dialogues)
        withRaw += 4 + d.raw.size();
    EXPECT_GT(withRaw, 25u << 20);

    auto host = load(fixture("big-file.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    ASSERT_TRUE(host->run(macro(*host, "Edit last"), *snapshot));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }, 120'000));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_TRUE(applyMacroResult(session, *snapshot, *host->lastResult(), "Edit last"));
    EXPECT_EQ(session.document().lines().back()->text, u8"edited 36000");
}

TEST_F(LuaHelper, ADocumentOverTheFrameLimitIsRefusedWithItsSize)
{
    using namespace hikari::application;
    const auto big = macroSnapshotOf(bigDocument(70'000, 1000), {});
    auto host = load(fixture("big-file.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready);
    EXPECT_FALSE(host->run(macro(*host, "Edit last"), big));
    ASSERT_TRUE(host->refusedSize());
    EXPECT_GT(*host->refusedSize(), hikari::backends::helper::kMaxPayload);
    EXPECT_EQ(host->state(), LuaScriptHost::State::Ready);

    ASSERT_TRUE(runMacro(*host, macro(*host, "Edit last"), macroSnapshotOf(bigDocument(2, 3), {}), run));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_FALSE(host->refusedSize());
}

TEST_F(LuaHelper, UndoPointsSplitTheRunIntoNamedSteps)
{
    using namespace hikari::application;
    auto session = macroSession();
    auto host = load(fixture("undo_points.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    auto runNamed = [&](const char *name) -> std::optional<MacroSnapshot> {
        run = {};
        auto snapshot = snapshotForMacro(session);
        if (!snapshot || !host->run(macro(*host, name), *snapshot, true) ||
            !waitFor([&] { return run.outcome.has_value(); }))
            return std::nullopt;
        return *snapshot;
    };
    const auto steps = session.historySize();

    auto snapshot = runNamed("Two steps");
    ASSERT_TRUE(snapshot);
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_EQ(host->lastResult()->undoSteps.size(), 1u);
    ASSERT_TRUE(applyMacroResult(session, *snapshot, *host->lastResult(), "Two steps"));
    EXPECT_EQ(texts(session), (std::vector<std::string>{"first", "second", "three", "added"}));
    ASSERT_EQ(session.historySize(), steps + 2);
    EXPECT_EQ(session.history()[steps].name, "Automation: First step");
    EXPECT_EQ(session.history()[steps + 1].name, "Automation: Two steps");
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(texts(session), (std::vector<std::string>{"first", "two", "three", "added"}));
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(texts(session), (std::vector<std::string>{"one", "two", "three"}));

    snapshot = runNamed("Named last");
    ASSERT_TRUE(snapshot);
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_TRUE(host->lastResult()->undoSteps.empty());
    ASSERT_TRUE(applyMacroResult(session, *snapshot, *host->lastResult(), "Named last"));
    EXPECT_EQ(session.history().back().name, "Automation: Named step");
    ASSERT_TRUE(session.undo());

    const auto before = session.historySize();
    snapshot = runNamed("Only an undo point");
    ASSERT_TRUE(snapshot);
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_TRUE(applyMacroResult(session, *snapshot, *host->lastResult(), "Only an undo point"));
    EXPECT_EQ(session.historySize(), before);
}

TEST_F(LuaHelper, UndoPointsAreDroppedWithAFailedRunAndRefusedInValidation)
{
    using namespace hikari::application;
    auto session = macroSession();
    auto host = load(fixture("undo_points.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    const auto snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);

    run = {};
    ASSERT_TRUE(host->run(macro(*host, "Step then error"), *snapshot, true));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Failed);
    EXPECT_TRUE(run.message.contains(QStringLiteral("broke after a step"))) << run.message.toStdString();

    run = {};
    ASSERT_TRUE(host->run(macro(*host, "Undo point while validating"), *snapshot, true));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::NotValid);
    EXPECT_TRUE(run.message.contains(
        QStringLiteral("Attempt to set an undo point in a context where it makes no sense to do so.")))
        << run.message.toStdString();
}

TEST_F(LuaHelper, RegisteredFiltersAreListedWithTheirPriorities)
{
    auto host = load(fixture("export_filters.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    using hikari::application::ScriptFilter;
    EXPECT_TRUE(host->info().macros.empty());
    EXPECT_EQ(host->info().filters,
              (std::vector<ScriptFilter>{{"Shout", "Upper-cases every line", 1500, true},
                                         {"Drop the first line", "", -10, false},
                                         {"Undo point", "", 0, false},
                                         {"Broken config", "", 0, true},
                                         {"Edits while configuring", "", 0, true}}));
}

TEST_F(LuaHelper, AFilterGetsItsSettingsAndChangesTheCopy)
{
    using namespace hikari::application;
    auto session = macroSession();
    auto host = load(fixture("export_filters.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    const auto snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);

    run = {};
    ASSERT_TRUE(host->filterConfig(0, *snapshot));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_TRUE(host->lastDialog());
    auto settings = *host->lastDialog();
    ASSERT_EQ(settings.controls.size(), 3u);
    EXPECT_EQ(settings.controls[0].label, "Prefix (" + std::to_string(snapshot->info.size() + snapshot->styles.size() +
                                                                        snapshot->dialogues.size()) +
                                              " lines, 0 options)");
    EXPECT_EQ(settings.controls[1].text, "> ");
    EXPECT_TRUE(settings.controls[2].checked);

    settings.controls[1].text = "* ";
    run = {};
    ASSERT_TRUE(host->runFilter(0, *snapshot, settings));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_TRUE(host->lastResult());
    std::vector<std::string> filtered;
    for (const auto &d : host->lastResult()->dialogues)
        filtered.push_back(d.text);
    EXPECT_EQ(filtered, (std::vector<std::string>{"* ONE!", "* TWO!", "* THREE!"}));
    EXPECT_FALSE(host->lastResult()->selected);

    run = {};
    ASSERT_TRUE(host->runFilter(1, *snapshot, {}));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    ASSERT_EQ(host->lastResult()->dialogues.size(), 2u);
    EXPECT_EQ(host->lastResult()->dialogues[0].text, "two");
    EXPECT_EQ(texts(session), (std::vector<std::string>{"one", "two", "three"}));
}

TEST_F(LuaHelper, FilterConfigWithoutAFunctionIsEmptyAndErrorsAreReported)
{
    auto session = macroSession();
    auto host = load(fixture("export_filters.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    const auto snapshot = hikari::application::snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    const auto finish = [&](bool sent) {
        return sent && waitFor([&] { return run.outcome.has_value(); });
    };

    run = {};
    ASSERT_TRUE(finish(host->filterConfig(1, *snapshot)));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_TRUE(host->lastDialog()->controls.empty());

    run = {};
    ASSERT_TRUE(finish(host->filterConfig(3, *snapshot)));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Failed);
    EXPECT_TRUE(run.message.startsWith(QStringLiteral("Runtime error in Lua config dialog function:\n")))
        << run.message.toStdString();
    EXPECT_TRUE(run.message.contains(QStringLiteral("no dialog today"))) << run.message.toStdString();

    run = {};
    ASSERT_TRUE(finish(host->filterConfig(4, *snapshot)));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Failed);

    run = {};
    ASSERT_TRUE(finish(host->runFilter(2, *snapshot, {})));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Failed);
    EXPECT_TRUE(run.message.contains(
        QStringLiteral("Attempt to set an undo point in a context where it makes no sense to do so.")))
        << run.message.toStdString();

    EXPECT_FALSE(host->runFilter(5, *snapshot, {}));
    EXPECT_FALSE(host->filterConfig(-1, *snapshot));
}

const hikari::application::MacroCheck *checkOf(const LuaScriptHost &host, const std::string &name)
{
    for (const auto &c : *host.lastChecks())
        if (host.info().macros[static_cast<std::size_t>(c.index)].name == name)
            return &c;
    return nullptr;
}

TEST_F(LuaHelper, ACheckAnswersEachMacrosValidationAndIsActiveWithinItsBudget)
{
    using namespace hikari::application;
    using Verdict = MacroCheck::Verdict;
    auto session = macroSession();
    const hikari::core::LineId l1{1}, l2{2};
    session.setSelection(Selection{l1, {l1}});
    auto host = load(fixture("checks.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    EXPECT_TRUE(host->info().macros[static_cast<std::size_t>(macro(*host, "Toggle"))].hasIsActive);
    const auto before = texts(session);
    auto check = [&] {
        const auto snapshot = macroSnapshotOf(session.document(), session.selection());
        return host->check(snapshot, std::chrono::milliseconds(300)) &&
               waitFor([&] { return !host->checking(); });
    };

    QElapsedTimer timer;
    timer.start();
    ASSERT_TRUE(check());
    EXPECT_LT(timer.elapsed(), 5'000) << "the endless validation stops at its budget";
    EXPECT_EQ(host->state(), LuaScriptHost::State::Ready);
    ASSERT_TRUE(host->lastChecks());
    EXPECT_EQ(host->lastChecks()->size(), 6u) << "Plain has neither function";
    EXPECT_FALSE(checkOf(*host, "Plain"));

    const auto *oneLine = checkOf(*host, "One line");
    ASSERT_TRUE(oneLine);
    EXPECT_EQ(oneLine->verdict, Verdict::Valid);
    EXPECT_EQ(oneLine->help, "Select one line");
    EXPECT_FALSE(oneLine->active);
    EXPECT_EQ(checkOf(*host, "Toggle")->verdict, Verdict::Valid);
    EXPECT_EQ(checkOf(*host, "Toggle")->active, std::optional<bool>(true));
    EXPECT_EQ(checkOf(*host, "Forever")->verdict, Verdict::TooSlow);
    const auto *raises = checkOf(*host, "Raises");
    EXPECT_EQ(raises->verdict, Verdict::Failed);
    EXPECT_NE(raises->help.find("validation broke"), std::string::npos) << raises->help;
    EXPECT_FALSE(raises->active) << "an isactive that raises shows no mark";
    const auto *dialog = checkOf(*host, "Shows a dialog");
    EXPECT_EQ(dialog->verdict, Verdict::Failed);
    EXPECT_NE(dialog->help.find("can't be shown while the menu checks"), std::string::npos) << dialog->help;
    EXPECT_EQ(checkOf(*host, "Edits")->verdict, Verdict::Valid);
    EXPECT_EQ(texts(session), before) << "a check's edits are dropped";

    session.setSelection(Selection{l1, {l1, l2}});
    ASSERT_TRUE(check());
    EXPECT_EQ(checkOf(*host, "One line")->verdict, Verdict::Invalid);
    EXPECT_EQ(checkOf(*host, "One line")->help, "Select one line");
    session.setSelection(Selection{l1, {l2}});
    ASSERT_TRUE(check());
    EXPECT_EQ(checkOf(*host, "Toggle")->active, std::optional<bool>(false));

    run = {};
    const auto snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot && host->run(macro(*host, "Plain"), *snapshot));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(host->lastResult()->dialogues[1].text, "plain ran");
}

TEST_F(LuaHelper, ARunSentDuringACheckStopsTheCheckAndRuns)
{
    using namespace hikari::application;
    auto session = macroSession();
    const hikari::core::LineId l1{1};
    session.setSelection(Selection{l1, {l1}});
    auto host = load(fixture("checks.lua"));
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    int finishedChecks = 0;
    QObject::connect(host.get(), &LuaScriptHost::checkFinished, [&] { ++finishedChecks; });
    const auto snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    ASSERT_TRUE(host->check(*snapshot, std::chrono::milliseconds(60'000)));
    EXPECT_TRUE(host->checking());
    EXPECT_FALSE(host->check(*snapshot, std::chrono::milliseconds(60'000))) << "one check at a time";

    QElapsedTimer timer;
    timer.start();
    run = {};
    ASSERT_TRUE(host->run(macro(*host, "Plain"), *snapshot));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }, 20'000));
    EXPECT_LT(timer.elapsed(), 10'000);
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(finishedChecks, 1);
    EXPECT_FALSE(host->checking());
    EXPECT_FALSE(host->lastChecks()) << "a stopped check has no answers";
}

TEST_F(LuaHelper, ProgressTaskThrottleAndSkewGradient)
{
    using namespace hikari::application;
    QTemporaryDir dir;
    ASSERT_TRUE(dir.isValid());
    const QString scriptPath = dir.filePath(QStringLiteral("task-flood.lua"));
    {
        QFile f(scriptPath);
        ASSERT_TRUE(f.open(QIODevice::WriteOnly));
        f.write("script_name = 'Task flood'\n"
                "aegisub.register_macro('Flood', '', function()\n"
                "  for i = 1, 5000 do aegisub.progress.task('step ' .. i) end\n"
                "end)\n"
                "aegisub.register_macro('Dialog', '', function()\n"
                "  aegisub.progress.task('first')\n"
                "  aegisub.progress.task('before dialog')\n"
                "  aegisub.dialog.display({ { class = 'label', label = 'ok', x = 0, y = 0 } })\n"
                "  aegisub.progress.task('after dialog')\n"
                "end)\n");
    }

    auto floodHost = load(scriptPath);
    ASSERT_EQ(floodHost->state(), LuaScriptHost::State::Ready) << floodHost->lastError().toStdString();
    ASSERT_TRUE(runToEnd(*floodHost, "Flood"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_LE(run.tasks.size(), 20);
    ASSERT_FALSE(run.tasks.isEmpty());
    EXPECT_EQ(run.tasks.front(), QStringLiteral("step 1"));
    EXPECT_EQ(run.tasks.back(), QStringLiteral("step 5000"));

    QString taskAtDialog;
    floodHost->setDialogHandler([&](const DialogRequest &request, LuaScriptHost::DialogReply reply) {
        taskAtDialog = run.tasks.isEmpty() ? QString() : run.tasks.back();
        auto result = initialDialogResult(request);
        result.pressed = 0;
        reply(result);
    });
    ASSERT_TRUE(runToEnd(*floodHost, "Dialog"));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(taskAtDialog, QStringLiteral("before dialog"));
    EXPECT_EQ(run.tasks.back(), QStringLiteral("after dialog"));

    std::string ass = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n"
                      "[V4+ Styles]\n"
                      "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, "
                      "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, "
                      "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
                      "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,"
                      "2,10,10,10,1\n\n"
                      "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    for (int i = 0; i < 5000; ++i) {
        if (i == 2500)
            ass += "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\clip(m 854 284 l 860 284 1168 447 1160 "
                   "447)\\1c&H130EE2&}Skew {\\1c&H20FFFF&}gradient {\\1c&HDAFDFF&}test\n";
        else
            ass += "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,Plain line\n";
    }
    std::vector<std::byte> bytes(ass.size());
    std::memcpy(bytes.data(), ass.data(), ass.size());
    EditSession session(hikari::core::loadAss(bytes).document);
    const auto lines = session.document().lines();
    ASSERT_EQ(lines.size(), 5000u);
    const auto selectedId = lines[2500]->id;
    session.setSelection(Selection{selectedId, {selectedId}});

    const std::string userDir = dir.path().toStdString();
    auto skewHost = load(QStringLiteral(HIKARI_AUTOLOAD_DIR "/skew gradient.lua"),
                         [userDir](const HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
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
    ASSERT_EQ(skewHost->state(), LuaScriptHost::State::Ready) << skewHost->lastError().toStdString();
    skewHost->setDialogHandler([](const DialogRequest &request, LuaScriptHost::DialogReply reply) {
        auto result = initialDialogResult(request);
        result.pressed = 0;
        reply(result);
    });
    run = {};
    const auto snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    ASSERT_TRUE(skewHost->run(macro(*skewHost, "Skew gradient"), *snapshot));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }, 30'000));
    EXPECT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    EXPECT_EQ(run.tasks.size(), 1);
    ASSERT_TRUE(skewHost->lastResult());
    EXPECT_GT(skewHost->lastResult()->dialogues.size(), 5000u);
}

TEST_F(LuaHelper, AssFoundationTagLookupParityAndCost)
{
    using namespace hikari::application;
    QTemporaryDir work;
    ASSERT_TRUE(work.isValid());
    const QString automation = work.filePath(QStringLiteral("Automation"));
    for (const char *sub : {"log", "autosave", "temp"})
        QDir().mkpath(automation + QLatin1Char('/') + QLatin1String(sub));
    disableDependencyControlUpdater(automation);

    std::set<std::string> fixtureBlocks;
    const QString fixturesRoot = QDir(QStringLiteral(HIKARI_LUA_FIXTURES "/../../fixtures")).canonicalPath();
    ASSERT_FALSE(fixturesRoot.isEmpty());
    QDirIterator it(fixturesRoot, {QStringLiteral("*.ass")}, QDir::Files, QDirIterator::Subdirectories);
    while (it.hasNext()) {
        QFile f(it.next());
        if (!f.open(QIODevice::ReadOnly))
            continue;
        const QByteArray data = f.readAll();
        const std::string text(data.constData(), static_cast<std::size_t>(data.size()));
        std::size_t pos = 0;
        while ((pos = text.find('{', pos)) != std::string::npos) {
            const std::size_t end = text.find('}', pos + 1);
            if (end == std::string::npos)
                break;
            if (end > pos + 1 && end - pos < 512)
                fixtureBlocks.insert(text.substr(pos + 1, end - pos - 1));
            pos = end + 1;
        }
    }
    ASSERT_GT(fixtureBlocks.size(), 20u);

    const QString corpusPath = work.filePath(QStringLiteral("corpus.txt"));
    {
        QFile f(corpusPath);
        ASSERT_TRUE(f.open(QIODevice::WriteOnly));
        for (const std::string &block : fixtureBlocks) {
            f.write(block.data(), static_cast<qint64>(block.size()));
            f.write("\n");
        }
    }

    const QString scriptPath = work.filePath(QStringLiteral("assf-tag-lookup.lua"));
    {
        QFile f(scriptPath);
        ASSERT_TRUE(f.open(QIODevice::WriteOnly));
        f.write(R"lua(
script_name = "ASSF tag lookup test"
aegisub.register_macro("Test", "", function()
    local ASS = require("l0.ASSFoundation")
    local re = require("aegisub.re")
    local tagMatch = re.compile("\\\\[^\\\\\\(]+(?:\\([^\\)]+\\)?[^\\\\]*)?")

    local function refLookup(raw)
        local s = raw:gsub("%(([^)]*)%)?", "(%1)")
        local matches = 0
        local hitTag, hitSig, hitStart, hitEnd, hitRaw
        for _, tag in pairs(ASS.tagMap) do
            for name, sig in pairs(tag.signatures) do
                if sig.pattern then
                    local res = {s:find(sig.pattern)}
                    if #res > 0 then
                        matches = matches + 1
                        local st, en = table.remove(res, 1), table.remove(res, 1)
                        hitTag, hitSig, hitStart, hitEnd, hitRaw = tag, name, st, en, res
                    end
                end
            end
        end
        assert(matches <= 1, "pattern overlap on: " .. raw)
        if hitTag then
            hitTag.props.signature = hitSig
            return hitTag.type({raw = hitRaw, tagProps = hitTag.props}), hitStart, hitEnd
        end
        local tagType = ASS.tagMap[s:sub(1, 1) == "\\" and "unknown" or "junk"]
        return ASS.Tag.Unknown({s, tagProps = tagType.props}), 1, #s
    end

    local cases = {
        "\\fscx120.5", "\\fscy80", "\\an5", "\\fr15", "\\frz-15.5", "\\fry-10", "\\frx10",
        "\\bord2.5", "\\xbord1", "\\ybord2", "\\shad3", "\\xshad-1", "\\yshad2",
        "\\r", "\\rAlt", "\\alpha&H80&", "\\alpha&H80", "\\1a&H80&", "\\2a&H80&", "\\3a&H80&", "\\4a&H80&",
        "\\1c&H112233&", "\\1c&H00112233", "\\c&H112233&", "\\2c&H112233&", "\\3c&H112233&", "\\4c&H112233&",
        "\\clip(m 0 0 l 10 0 10 10)", "\\clip(2,m 0 0 l 10 0 10 10)", "\\clip(0,0,10,10)",
        "\\iclip(m 0 0 l 10 0 10 10)", "\\iclip(2,m 0 0 l 10 0 10 10)", "\\iclip(0,0,10,10)",
        "\\p1", "\\be2", "\\blur1.5", "\\fax0.2", "\\fay-0.2", "\\b1", "\\b700",
        "\\i1", "\\i0", "\\u1", "\\s1", "\\fsp2.5", "\\fs36", "\\fnArial",
        "\\k50", "\\kf50", "\\K50", "\\ko50", "\\pos(100,200)", "\\pos(10,20",
        "\\move(1,2,3,4)", "\\move(1,2,3,4,5,6)", "\\org(100,200)", "\\q2",
        "\\fad(100,200)", "\\fade(0,128,255,0,100,200,300)",
        "\\t(\\fs20)", "\\t(1.5,\\fs20)", "\\t(0,500,\\fs20)", "\\t(0,500,1.5,\\fs20)",
        "\\fs20junk", "\\be", "\\fs", "\\fr", "\\clip(bad)", "\\t(bad)", "\\foo123", "\\zzz", "plain junk"
    }
    local seen = {}
    for _, c in ipairs(cases) do seen[c] = true end
    local fh = assert(io.open(aegisub.decode_path("?user") .. "/../corpus.txt", "r"))
    for block in fh:lines() do
        for token in tagMatch:gfind(block) do
            if not seen[token] then
                seen[token] = true
                cases[#cases + 1] = token
            end
        end
    end
    fh:close()

    for _, raw in ipairs(cases) do
        local rTag, rStart, rEnd = refLookup(raw)
        local gTag, gStart, gEnd = ASS:getTagFromString(raw)
        assert(gTag.class == rTag.class, "class mismatch on " .. raw)
        assert(gTag.__tag.name == rTag.__tag.name, "name mismatch on " .. raw)
        assert(gTag.__tag.signature == rTag.__tag.signature, "sig mismatch on " .. raw)
        assert(gStart == rStart and gEnd == rEnd, "span mismatch on " .. raw)
        assert(gTag:getTagString() == rTag:getTagString(), "string mismatch on " .. raw)
    end

    local findCalls = 0
    local origFind = string.find
    string.find = function(...)
        findCalls = findCalls + 1
        return origFind(...)
    end
    local ok, err = pcall(function()
        for _ = 1, 4 do
            for i = 1, 50 do
                ASS:getTagFromString(cases[i])
            end
        end
    end)
    string.find = origFind
    assert(ok, err)

    ASS.tagMap.custom_test_tag = {
        overrideName = "\\zcustom",
        type = ASS.Number,
        signatures = { default = { pattern = "^\\zcustom([%d%.]+)", format = "\\zcustom%.2N" } },
        props = { name = "custom_test_tag" }
    }
    local cTag, cStart, cEnd = ASS:getTagFromString("\\zcustom42")
    ASS.tagMap.custom_test_tag = nil
    local customOk = (cTag.__tag.name == "custom_test_tag" and cTag.value == 42 and cStart == 1 and cEnd == 10) and 1 or 0

    aegisub.log("CASES=%d FIND_CALLS=%d CUSTOM_OK=%d", #cases, findCalls, customOk)
end)
)lua");
    }

    AutomationPathContext paths;
    paths.automationDir = automation.toStdString();
#ifdef _WIN32
    paths.windows = true;
#endif
    auto host = load(scriptPath, [&](const HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
        if (r.service != HostService::DecodePath)
            return reply(HostServiceReply::unavailable());
        HostServiceReply out;
        out.strings = {decodeAutomationPath(r.strings.at(0), paths)};
        reply(out);
    });
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    ASSERT_TRUE(runToEnd(*host, "Test", 30'000));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    const QString summary = run.log.join(QString());
    int casesCount = 0, findCalls = 0, customOk = 0;
    ASSERT_EQ(std::sscanf(summary.toUtf8().constData(), "CASES=%d FIND_CALLS=%d CUSTOM_OK=%d", &casesCount, &findCalls,
                          &customOk),
              3)
        << summary.toStdString();
    EXPECT_GT(casesCount, 100);
    EXPECT_EQ(customOk, 1);
    EXPECT_LE(findCalls, 600);
}

TEST_F(LuaHelper, AssFoundationEffectiveTagsMemo)
{
    using namespace hikari::application;
    QTemporaryDir work;
    ASSERT_TRUE(work.isValid());
    const QString automation = work.filePath(QStringLiteral("Automation"));
    for (const char *sub : {"log", "autosave", "temp"})
        QDir().mkpath(automation + QLatin1Char('/') + QLatin1String(sub));
    disableDependencyControlUpdater(automation);

    const QString scriptPath = work.filePath(QStringLiteral("assf-eff-tags.lua"));
    {
        QFile f(scriptPath);
        ASSERT_TRUE(f.open(QIODevice::WriteOnly));
        f.write(R"lua(
script_name = "ASSF effective tags memo test"
aegisub.register_macro("Test", "", function(subs, sel)
    local LineCollection = require("a-mo.LineCollection")
    local Line = require("a-mo.Line")
    local ASS = require("l0.ASSFoundation")
    local lines = LineCollection(subs, sel)

    local function tagListKey(tl)
        local parts = {}
        for k, v in pairs(tl.tags) do
            parts[#parts + 1] = k .. "=" .. v:getTagString()
        end
        table.sort(parts)
        local tparts = {}
        for i = 1, #tl.transforms do
            tparts[i] = tl.transforms[i]:getTagString()
        end
        local mparts = {}
        for i = 1, #tl.multiTags do
            mparts[i] = tl.multiTags[i]:getTagString()
        end
        local r = tl.reset and tl.reset:getTagString() or ""
        return table.concat(parts, ";") .. "|T:" .. table.concat(tparts, ";") .. "|M:" .. table.concat(mparts, ";") .. "|R:" .. r
    end

    local function checkParity(data, label)
        local rawText = data:getString()
        local freshLine = Line(data.line, data.line.parentCollection, { text = rawText })
        for i = 1, #data.sections do
            for _, incDef in ipairs({false, true}) do
                for _, incPrev in ipairs({false, true}) do
                    for _, copyTags in ipairs({false, true}) do
                        local got = data:getEffectiveTags(i, incDef, incPrev, copyTags)
                        local refData = ASS:parse(freshLine)
                        local exp = refData:getEffectiveTags(i, incDef, incPrev, copyTags)
                        assert(tagListKey(got) == tagListKey(exp),
                            string.format("%s sec=%d def=%s prev=%s copy=%s\ngot: %s\nexp: %s",
                                label, i, tostring(incDef), tostring(incPrev), tostring(copyTags),
                                tagListKey(got), tagListKey(exp)))
                    end
                end
            end
        end
    end

    local mergeCalls = 0
    lines:runCallback(function(_, line)
        if line.actor == "parity" then
            local data = ASS:parse(line)
            checkParity(data, "initial")

            -- Caller mutating returned TagList with copyTags=false must not corrupt memo
            local tl = data:getEffectiveTags(-1, false, true, false)
            local beforeKey = tagListKey(tl)
            tl.tags.fontsize = nil
            tl:filterTags("bold")
            assert(tagListKey(data:getEffectiveTags(-1, false, true, false)) == beforeKey, "caller mutated memo")

            -- Direct section.tags mutation
            data.sections[1].tags[1] = ASS:createTag("fontsize", 77)
            checkParity(data, "direct-replace")
            table.insert(data.sections[1].tags, ASS:createTag("blur", 3.5))
            checkParity(data, "direct-insert")
            table.remove(data.sections[1].tags)
            checkParity(data, "direct-remove")

            -- In-place alpha master value change when child \1a is in same section
            local alphaTag = data.sections[3].tags[1]
            alphaTag.value = 0x80
            checkParity(data, "alpha-equal")
            alphaTag.value = 0x40
            checkParity(data, "alpha-diff")

            -- Direct transform inner tags mutation
            local tr = data.sections[5].tags[1]
            table.insert(tr.tags.tags, ASS:createTag("outline", 9))
            checkParity(data, "direct-transform")

            -- Standard ASSFoundation mutations
            data:insertTags(ASS:createTag("italic", 1), 1)
            checkParity(data, "insertTags")
            data:removeTags("blur")
            checkParity(data, "removeTags")
        else
            local data = ASS:parse(line)
            local origMerge = ASS.TagList.merge
            ASS.TagList.merge = function(...)
                mergeCalls = mergeCalls + 1
                return origMerge(...)
            end
            local ok, err = pcall(function()
                data:getTextExtents()
                data:getDefaultTags()
                data:getEffectiveTags(-1, true, true, false)
            end)
            ASS.TagList.merge = origMerge
            assert(ok, err)
        end
    end)

    aegisub.log("MERGE_CALLS=%d", mergeCalls)
end)
)lua");
    }

    std::string ass = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n"
                      "[V4+ Styles]\n"
                      "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, "
                      "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, "
                      "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
                      "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,"
                      "2,10,10,10,1\n"
                      "Style: Alt,Arial,32,&H0000FFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,1,"
                      "8,10,10,10,1\n\n"
                      "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                      "Dialogue: 0,0:00:00.00,0:00:05.00,Default,parity,0,0,0,,{\\fs30\\an7\\pos(100,200)\\clip(m 0 0 l 10 10)}a"
                      "{\\alpha&H40&\\1a&H80&\\k20}b"
                      "{\\t(0,500,\\fs60\\1c&H112233&)}c"
                      "{\\fs50\\rAlt\\bord3}d\n"
                      "Dialogue: 0,0:00:00.00,0:00:05.00,Default,perf,0,0,0,,";
    for (int s = 0; s < 20; ++s)
        ass += "{\\fs" + std::to_string(20 + s) + "\\bord" + std::to_string(1 + (s % 4)) + "}w" + std::to_string(s);
    ass += "\n";

    std::vector<std::byte> bytes(ass.size());
    std::memcpy(bytes.data(), ass.data(), ass.size());
    EditSession session(hikari::core::loadAss(bytes).document);
    const auto lines = session.document().lines();
    ASSERT_EQ(lines.size(), 2u);
    session.setSelection(Selection{lines[0]->id, {lines[0]->id, lines[1]->id}});

    AutomationPathContext paths;
    paths.automationDir = automation.toStdString();
#ifdef _WIN32
    paths.windows = true;
#endif
    auto host = load(scriptPath, [&](const HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
        if (r.service == HostService::DecodePath) {
            HostServiceReply out;
            out.strings = {decodeAutomationPath(r.strings.at(0), paths)};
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
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    run = {};
    const auto snapshot = snapshotForMacro(session);
    ASSERT_TRUE(snapshot);
    ASSERT_TRUE(host->run(macro(*host, "Test"), *snapshot));
    ASSERT_TRUE(waitFor([&] { return run.outcome.has_value(); }, 30'000));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    const QString summary = run.log.join(QString());
    int mergeCalls = -1;
    ASSERT_EQ(std::sscanf(summary.toUtf8().constData(), "MERGE_CALLS=%d", &mergeCalls), 1) << summary.toStdString();
    EXPECT_LE(mergeCalls, 40);
}

TEST_F(LuaHelper, ReWrapperCachesCompiledPatterns)
{
    QTemporaryDir work;
    ASSERT_TRUE(work.isValid());
    const QString scriptPath = work.filePath(QStringLiteral("re-cache.lua"));
    {
        QFile f(scriptPath);
        ASSERT_TRUE(f.open(QIODevice::WriteOnly));
        f.write(R"lua(
script_name = "re cache test"
aegisub.register_macro("Test", "", function()
    local re = require("aegisub.re")
    local impl = require("aegisub.__re_impl")
    local compiles = 0
    local origCompile = impl.compile
    impl.compile = function(...)
        compiles = compiles + 1
        return origCompile(...)
    end

    local ok, err = pcall(function()
        -- Parity across all static wrappers vs re.compile
        local pat = "\\\\fs(\\d+)"
        local compiled = re.compile(pat)
        local sample = "{\\fs20}hi{\\fs35}bye"
        assert(re.sub(sample, pat, "") == compiled:sub(sample, ""))
        assert(re.sub(sample, pat, function(m) return "[" .. m .. "]" end) ==
               compiled:sub(sample, function(m) return "[" .. m .. "]" end))
        assert(#re.find(sample, pat) == #compiled:find(sample))
        assert(re.match("abc123", "([a-z]+)(\\d+)")[2].str == "abc")
        assert(#re.split("a,b,,c", ",", true) == 3)

        -- Repeated calls reuse one compiled regex
        compiles = 0
        for i = 1, 200 do
            local out = re.sub("{\\fs20}line " .. i, "\\\\fs\\d+", "")
            assert(out == "{}line " .. i)
        end
        local repeatCompiles = compiles

        -- Flags are keyed separately
        compiles = 0
        for _ = 1, 10 do
            assert(re.find("ABC", "abc") == nil)
            assert(re.find("ABC", "abc", re.ICASE) ~= nil)
        end
        local flagCompiles = compiles

        -- LRU eviction at 64 entries: touching p1 keeps p1 and evicts p2
        compiles = 0
        for i = 1, 64 do
            assert(re.sub("x" .. i, "x" .. i, "y") == "y")
        end
        assert(compiles == 64, "expected 64 fills, got " .. compiles)
        assert(re.sub("x1", "x1", "y") == "y")
        assert(compiles == 64, "p1 should hit")
        assert(re.sub("x65", "x65", "y") == "y")
        assert(compiles == 65, "p65 should miss and evict p2")
        assert(re.sub("x1", "x1", "y") == "y")
        assert(compiles == 65, "p1 should still be cached after eviction")
        assert(re.sub("x2", "x2", "y") == "y")
        assert(compiles == 66, "p2 should have been evicted")

        -- Empty and invalid patterns still raise and are not cached
        local okEmpty, errEmpty = pcall(re.sub, "a", "", "b")
        assert(not okEmpty and tostring(errEmpty):find("must not be empty", 1, true))
        local okBad1 = pcall(re.sub, "a", "(unclosed", "b")
        local okBad2 = pcall(re.sub, "a", "(unclosed", "b")
        assert(not okBad1 and not okBad2)

        -- Active iterator survives cache eviction, and re-entrant re.sub works
        local seen = {}
        for m in re.gfind("a1 a2 a3", "a\\d") do
            seen[#seen + 1] = m
            for j = 100, 170 do
                re.sub("z" .. j, "z" .. j, "q")
            end
        end
        assert(table.concat(seen, ",") == "a1,a2,a3")
        local nested = re.sub("a1 b2", "([a-z]\\d)", function(s)
            return re.sub(s, "\\d", "X")
        end)
        assert(nested == "aX bX")

        aegisub.log("REPEAT=%d FLAGS=%d", repeatCompiles, flagCompiles)
    end)
    impl.compile = origCompile
    assert(ok, err)
end)
)lua");
    }

    auto host = load(scriptPath);
    ASSERT_EQ(host->state(), LuaScriptHost::State::Ready) << host->lastError().toStdString();
    ASSERT_TRUE(runToEnd(*host, "Test", 30'000));
    ASSERT_EQ(*run.outcome, LuaScriptHost::RunOutcome::Ok) << run.message.toStdString();
    const QString summary = run.log.join(QString());
    int repeatCompiles = -1, flagCompiles = -1;
    ASSERT_EQ(std::sscanf(summary.toUtf8().constData(), "REPEAT=%d FLAGS=%d", &repeatCompiles, &flagCompiles), 2)
        << summary.toStdString();
    EXPECT_EQ(repeatCompiles, 1);
    EXPECT_EQ(flagCompiles, 2);
}
