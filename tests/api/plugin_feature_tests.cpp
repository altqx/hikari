#include "document_counters.h"
#include "fake_host.h"
#include "script_client.h"

#include <gtest/gtest.h>

using namespace hikari;
using namespace hikari::api;
using namespace hikari::api::testing;

namespace {

class PluginFeatures : public ::testing::Test {
protected:
    Result call(std::string_view operation, std::string_view params, const Caller &caller = chains())
    {
        auto parsed = Json::parse(params);
        EXPECT_TRUE(parsed) << params;
        return client.call(caller, operation, *parsed);
    }

    void callLater(std::string_view operation, std::string_view params, std::optional<Result> &out,
                   const Caller &caller = chains())
    {
        api.call(caller, operation, *Json::parse(params), [&out](Result r) { out = std::move(r); });
    }

    static Caller chains() { return Caller{"plugin:example.chains", "Chains", false}; }

    FakeHost host;
    FakeMacros &macros = host.macros;
    Api api{host.host()};
    ScriptClient client{api};
};

const std::string &code(const Result &result)
{
    static const std::string none;
    return result ? none : result.error().code;
}

std::string reason(const Result &result)
{
    if (result)
        return {};
    const Json *r = result.error().data.find("reason");
    return r ? r->asString() : std::string();
}

std::string fromBase64(std::string_view text)
{
    constexpr std::string_view kDigits = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::string out;
    unsigned bits = 0;
    int count = 0;
    for (const char c : text) {
        const auto digit = kDigits.find(c);
        if (digit == std::string_view::npos)
            break;
        bits = (bits << 6) | unsigned(digit);
        if ((count += 6) >= 8)
            out += char((bits >> (count -= 8)) & 0xFF);
    }
    return out;
}

}

TEST_F(PluginFeatures, MacrosListsTheLoadedMacrosAndFiltersByQuery)
{
    const Result all = call("automation.macros", "{}");
    ASSERT_TRUE(all) << all.error().message;
    EXPECT_EQ(all->find("macros")->asArray().size(), 3u);
    const Result shift = call("automation.macros", R"({"query": "SHIFT"})", aiCaller());
    ASSERT_TRUE(shift) << shift.error().message;
    ASSERT_EQ(shift->find("macros")->asArray().size(), 1u);
    const Json &row = shift->find("macros")->asArray()[0];
    EXPECT_EQ(row.find("file")->asString(), "fade.lua");
    EXPECT_EQ(row.find("ordinal")->asInt(), 1);
    EXPECT_FALSE(row.find("enabled")->asBool());
    EXPECT_EQ(row.find("disabledReason")->asString(), "Not shown here.");
}

TEST_F(PluginFeatures, RunMacroIsForPluginsOnly)
{
    for (const Caller &caller : {aiCaller(), Caller{"mcp:c", "C"}}) {
        std::optional<Result> out;
        callLater("automation.run_macro", R"({"file": "fade.lua", "macro": "Fade"})", out, caller);
        ASSERT_TRUE(out.has_value());
        EXPECT_EQ(code(*out), errors::kNotGranted) << caller.id;
    }
    EXPECT_TRUE(macros.requests.empty());
}

TEST_F(PluginFeatures, RunMacroPassesTheAnswersAndAnswersWithTheOutcomeWhenTheMacroEnds)
{
    macros.next = LuaRun{"applied", "", "3 lines", "fade.lua"};
    std::optional<Result> out;
    callLater("automation.run_macro", R"({"file": "fade.lua", "macro": "Fade", "show": "prefilled",
        "answers": [{"key": "0123456789abcdef", "values": {"n": 3, "name": "x", "on": true, "f": 0.5}, "button": "OK"}]})",
              out);
    EXPECT_FALSE(out.has_value());
    ASSERT_EQ(macros.requests.size(), 1u);
    const MacroRequest &request = macros.requests[0];
    EXPECT_EQ(request.file, "fade.lua");
    EXPECT_EQ(request.macro, "Fade");
    EXPECT_TRUE(request.showAnswered);
    ASSERT_EQ(request.answers.size(), 1u);
    EXPECT_EQ(request.answers[0].key, "0123456789abcdef");
    EXPECT_EQ(request.answers[0].button, "OK");
    const application::NamedDialogValues expected{
        {"n", 3}, {"name", std::string("x")}, {"on", true}, {"f", 0.5}};
    EXPECT_EQ(request.answers[0].values, expected);
    macros.finish();
    ASSERT_TRUE(out.has_value());
    ASSERT_TRUE(*out) << (*out).error().message;
    EXPECT_EQ((*out)->find("outcome")->asString(), "applied");
    EXPECT_EQ((*out)->find("log")->asString(), "3 lines");
}

TEST_F(PluginFeatures, RunMacroAnswersWithTheDialogsItsRunGotAsMacroRanGivesThem)
{
    const auto document = *host.workspace().editingTarget();
    macros.next = LuaRun{"applied", "", "", "fade.lua", document,
                         {DialogAnswer{"0123456789abcdef", {{"n", 3}}, "OK",
                                       {DialogControlInfo{"n", "intedit", "Times", {}, {}, 1.0, 9.0, {}}}}}};
    std::optional<Result> out;
    callLater("automation.run_macro", R"({"file": "fade.lua", "macro": "Fade"})", out);
    macros.finish();
    ASSERT_TRUE(out && *out) << (*out).error().message;
    const Json &dialog = (*out)->find("dialogs")->asArray().at(0);
    EXPECT_EQ(dialog.find("key")->asString(), "0123456789abcdef");
    EXPECT_EQ(dialog.find("values")->find("n")->asInt(), 3);
    EXPECT_EQ(dialog.find("button")->asString(), "OK");
    const Json &control = dialog.find("controls")->asArray().at(0);
    EXPECT_EQ(control.find("name")->asString(), "n");
    EXPECT_EQ(control.find("label")->asString(), "Times");
    EXPECT_EQ(control.find("max")->asNumber(), 9.0);
}

TEST_F(PluginFeatures, RunMacroLeavesOutTheDialogsOfADocumentTheCallerCannotSee)
{
    const application::DocumentId elsewhere{host.workspace().editingTarget()->value + 1000};
    macros.next = LuaRun{"applied", "", "", "fade.lua", elsewhere, {DialogAnswer{"0123456789abcdef", {{"n", 3}}, "OK"}}};
    std::optional<Result> out;
    callLater("automation.run_macro", R"({"file": "fade.lua", "macro": "Fade"})", out);
    macros.finish();
    ASSERT_TRUE(out && *out) << (*out).error().message;
    EXPECT_EQ((*out)->find("outcome")->asString(), "applied");
    EXPECT_EQ((*out)->find("dialogs"), nullptr);

    Caller everywhere = chains();
    everywhere.allDocuments = true;
    out.reset();
    callLater("automation.run_macro", R"({"file": "fade.lua", "macro": "Fade"})", out, everywhere);
    macros.finish();
    ASSERT_TRUE(out && *out) << (*out).error().message;
    EXPECT_EQ((*out)->find("dialogs")->asArray().size(), 1u);
}

TEST_F(PluginFeatures, RunMacroRejectsAKeyThatIsNotADialogKey)
{
    EXPECT_EQ(code(call("automation.run_macro", R"({"file": "fade.lua", "macro": "Fade",
        "answers": [{"key": "not-a-key", "values": {}}]})")),
              errors::kInvalidParams);
}

TEST_F(PluginFeatures, RunMacroSaysWhyItCouldNotStart)
{
    const auto run = [&] { return call("automation.run_macro", R"({"file": "fade.lua", "macro": "Fade"})"); };
    macros.start = MacroStart::Busy;
    EXPECT_EQ(code(run()), errors::kBusy);
    macros.start = MacroStart::NotFound;
    EXPECT_EQ(code(run()), errors::kNotFound);
    for (const auto &[start, why] : {std::pair{MacroStart::NoDocument, "no_document"},
                                     std::pair{MacroStart::Ambiguous, "ambiguous"},
                                     std::pair{MacroStart::Disabled, "disabled"}}) {
        macros.start = start;
        const Result result = run();
        EXPECT_EQ(code(result), errors::kRefused) << why;
        EXPECT_EQ(reason(result), why);
    }
}

TEST_F(PluginFeatures, AMacroRunsOnTheSelectionThePluginSetJustBefore)
{
    std::set<core::LineId> seen;
    macros.onRun = [&] { seen = host.target()->selection().selected; };
    ASSERT_TRUE(call("selection.set", R"({"selected": [2]})"));
    std::optional<Result> out;
    callLater("automation.run_macro", R"({"file": "fade.lua", "macro": "Fade"})", out);
    EXPECT_EQ(seen, std::set<core::LineId>{core::LineId{2}});
    macros.finish();
    ASSERT_TRUE(out && *out);
    ASSERT_TRUE(call("selection.set", R"({"selected": [1, 3]})"));
    callLater("automation.run_macro", R"({"file": "fade.lua", "macro": "Fade"})", out);
    EXPECT_EQ(seen, (std::set<core::LineId>{core::LineId{1}, core::LineId{3}}));
}

TEST_F(PluginFeatures, MacroRanTellsSubscribersTheOutcomeAndTheAnswersToReplay)
{
    std::vector<Event> heard;
    api.subscribe(chains(), {"macro.ran"}, [&](const Event &e) { heard.push_back(e); });
    const auto document = *host.workspace().editingTarget();
    api.macroRan(document, "fade.lua", "Fade", "applied",
                 {DialogAnswer{"0123456789abcdef", {{"n", 3}, {"name", std::string("x")}}, "OK"}});
    ASSERT_EQ(heard.size(), 1u);
    const Json &data = heard[0].data;
    EXPECT_EQ(data.find("document")->asInt(), std::int64_t(document.value));
    EXPECT_EQ(data.find("file")->asString(), "fade.lua");
    EXPECT_EQ(data.find("macro")->asString(), "Fade");
    EXPECT_EQ(data.find("outcome")->asString(), "applied");
    EXPECT_TRUE(data.find("ok")->asBool());
    const Json &dialog = data.find("dialogs")->asArray().at(0);
    EXPECT_EQ(dialog.find("key")->asString(), "0123456789abcdef");
    EXPECT_EQ(dialog.find("values")->find("n")->asInt(), 3);
    EXPECT_EQ(dialog.find("values")->find("name")->asString(), "x");
    EXPECT_EQ(dialog.find("button")->asString(), "OK");
}

TEST_F(PluginFeatures, CommandsListGivesHotkeysMacrosAndPluginCommandsByKind)
{
    const Result result = call("commands.list", "{}");
    ASSERT_TRUE(result) << result.error().message;
    std::map<std::string, std::string> kinds;
    for (const Json &c : result->find("commands")->asArray())
        kinds[c.find("command")->asString()] = c.find("kind")->asString();
    EXPECT_EQ(kinds["GLOBAL_SAVE_SUBS"], "hotkey");
    EXPECT_EQ(kinds["macro:fade.lua:0"], "macro");
    EXPECT_EQ(kinds["plugin.org.example.word-count.count"], "plugin");

    const Result video = call("commands.list", R"({"window": "video"})");
    ASSERT_TRUE(video);
    for (const Json &c : video->find("commands")->asArray())
        EXPECT_EQ(c.find("kind")->asString(), "hotkey");
}

TEST_F(PluginFeatures, CommandsRunStartsAMacroOrAnotherPluginsCommand)
{
    ASSERT_TRUE(call("commands.run", R"({"command": "macro:fade.lua:0"})"));
    ASSERT_EQ(macros.requests.size(), 1u);
    EXPECT_EQ(macros.requests[0].macro, "Fade");
    macros.finish();
    ASSERT_TRUE(call("commands.run", R"({"command": "plugin.org.example.word-count.count"})"));
    EXPECT_EQ(host.fakePlugins.runs, std::vector<std::string>{"org.example.word-count/count"});
    EXPECT_EQ(code(call("commands.run", R"({"command": "plugin.org.example.word-count.count"})",
                        Caller{"plugin:org.example.word-count", "Word count", false})),
              errors::kRefused);
}

TEST_F(PluginFeatures, MarksBelongToTheCallingPlugin)
{
    const Result set = call("marks.set", R"({"marks": [{"line": 1, "colour": "warning", "tooltip": "Changed"},
        {"line": 3, "colour": "danger", "tooltip": "Removed"}]})");
    ASSERT_TRUE(set) << set.error().message;
    EXPECT_EQ(set->find("marked")->asInt(), 2);
    ASSERT_TRUE(call("marks.set", R"({"marks": [{"line": 1, "colour": "accent", "tooltip": "Mine"}]})",
                     Caller{"plugin:example.other", "Other", false}));

    const Result list = call("marks.list", "{}");
    ASSERT_TRUE(list);
    ASSERT_EQ(list->find("marks")->asArray().size(), 2u);
    EXPECT_EQ(list->find("marks")->asArray()[0].find("colour")->asString(), "warning");
    const auto document = *host.workspace().editingTarget();
    EXPECT_EQ(host.marks.shown(document).at(1).size(), 2u);

    ASSERT_TRUE(call("marks.clear", R"({"lines": [1]})"));
    EXPECT_EQ(call("marks.list", "{}")->find("marks")->asArray().size(), 1u);
    ASSERT_TRUE(call("marks.clear", "{}"));
    EXPECT_TRUE(call("marks.list", "{}")->find("marks")->asArray().empty());
    EXPECT_EQ(host.marks.shown(document).at(1).at(0).owner, "plugin:example.other");
}

TEST_F(PluginFeatures, MarksRefuseOtherCallersAndUnknownLines)
{
    EXPECT_EQ(code(call("marks.set", R"({"marks": [{"line": 1, "colour": "accent", "tooltip": "x"}]})", aiCaller())),
              errors::kNotGranted);
    EXPECT_EQ(code(call("marks.list", "{}", aiCaller())), errors::kNotGranted);
    EXPECT_EQ(code(call("marks.set", R"({"marks": [{"line": 99, "colour": "accent", "tooltip": "x"}]})")),
              errors::kNotFound);
    EXPECT_EQ(code(call("marks.set", R"({"marks": [{"line": 1, "colour": "pink", "tooltip": "x"}]})")),
              errors::kInvalidParams);
    EXPECT_EQ(code(call("marks.set", R"({"marks": [{"line": 1, "colour": "accent", "tooltip": ""}]})")),
              errors::kInvalidParams);
}

TEST_F(PluginFeatures, ProblemsBelongToTheCallingPluginAndListInDocumentOrder)
{
    const auto revision = [&] { return std::to_string(host.target()->revision()); };
    const Result set = call("problems.set", R"({"revision": )" + revision() + R"(, "problems": [
        {"line": 3, "from": 0, "to": 7, "severity": "warning", "message": "Second"},
        {"line": 1, "from": 6, "to": 11, "severity": "error", "message": "First", "code": "rule",
         "fixes": [{"title": "Use here", "edits": [{"from": 6, "to": 11, "insert": "here"}]}]}]})");
    ASSERT_TRUE(set) << set.error().message;
    EXPECT_EQ(set->find("count")->asInt(), 2);
    ASSERT_TRUE(call("problems.set", R"({"revision": )" + revision() + R"(, "set": "style", "problems": [
        {"line": 1, "severity": "hint", "message": "Other"}]})", Caller{"plugin:example.other", "Other", false}));

    const Result list = call("problems.list", "{}", aiCaller());
    ASSERT_TRUE(list) << list.error().message;
    const Json::Array &problems = list->find("problems")->asArray();
    ASSERT_EQ(problems.size(), 3u);
    EXPECT_EQ(problems[0].find("message")->asString(), "Other");
    EXPECT_EQ(problems[1].find("message")->asString(), "First");
    EXPECT_EQ(problems[1].find("source")->find("id")->asString(), "example.chains");
    EXPECT_EQ(problems[2].find("message")->asString(), "Second");
    EXPECT_EQ(call("problems.list", R"({"severity": "warning"})")->find("problems")->asArray().size(), 2u);

    ASSERT_TRUE(call("problems.clear", "{}", Caller{"plugin:example.other", "Other", false}));
    EXPECT_EQ(call("problems.list", "{}")->find("problems")->asArray().size(), 2u);
}

TEST_F(PluginFeatures, AQuickFixIsOneUndoStepAndGoesStaleWhenTheLineChanges)
{
    const auto document = *host.workspace().editingTarget();
    const auto revision = [&] { return std::to_string(host.target()->revision()); };
    ASSERT_TRUE(call("problems.set", R"({"revision": )" + revision() + R"(, "problems": [
        {"line": 1, "from": 6, "to": 11, "severity": "error", "message": "First",
         "fixes": [{"title": "Use here", "edits": [{"from": 6, "to": 11, "insert": "here"}]}]}]})"));
    const std::string id = call("problems.list", "{}")->find("problems")->asArray()[0].find("id")->asString();
    const Result fixed = call("problems.fix", R"({"problem": ")" + id + R"(", "fix": 0})", aiCaller());
    ASSERT_TRUE(fixed) << fixed.error().message;
    EXPECT_EQ(host.target()->document().lines()[0]->text, u8"Hello here");

    ASSERT_TRUE(call("problems.set", R"({"revision": )" + revision() + R"(, "problems": [
        {"line": 3, "from": 0, "to": 7, "severity": "error", "message": "x",
         "fixes": [{"title": "t", "edits": [{"from": 0, "to": 7, "insert": "Admiral"}]}]}]})"));
    const std::string later = call("problems.list", "{}")->find("problems")->asArray()[0].find("id")->asString();
    host.problems.refresh(document, host.target()->document());
    EXPECT_EQ(code(call("problems.fix", R"({"problem": "nope", "fix": 0})")), errors::kNotFound);
    EXPECT_EQ(code(call("problems.fix", R"({"problem": ")" + later + R"(", "fix": 3})")), errors::kInvalidParams);
}

TEST_F(PluginFeatures, ProblemsRefuseOtherCallersBadRangesAndAMovedRevision)
{
    const auto revision = std::to_string(host.target()->revision());
    EXPECT_EQ(code(call("problems.set", R"({"revision": )" + revision + R"(, "problems": []})", aiCaller())),
              errors::kNotGranted);
    EXPECT_EQ(code(call("problems.set", R"({"revision": )" + revision + R"(, "problems": [
        {"line": 1, "from": 3, "severity": "error", "message": "x"}]})")), errors::kInvalidParams);
    EXPECT_EQ(code(call("problems.set", R"({"revision": )" + revision + R"(, "problems": [
        {"line": 1, "from": 3, "to": 99, "severity": "error", "message": "x"}]})")), errors::kInvalidParams);
    EXPECT_EQ(code(call("problems.set", R"({"revision": )" + revision + R"(, "problems": [
        {"line": 99, "severity": "error", "message": "x"}]})")), errors::kNotFound);
    EXPECT_EQ(code(call("problems.set", R"({"revision": 999999, "problems": []})")), errors::kStaleRevision);
}

TEST_F(PluginFeatures, FramesComeScaledAsLumaOrBgra)
{
    const Result bgra = call("video.frames", R"({"from": 2, "to": 6, "stride": 2, "maxEdge": 64, "format": "bgra"})");
    ASSERT_TRUE(bgra) << bgra.error().message;
    EXPECT_EQ(bgra->find("width")->asInt(), 64);
    EXPECT_EQ(bgra->find("height")->asInt(), 36);
    const Json::Array &frames = bgra->find("frames")->asArray();
    ASSERT_EQ(frames.size(), 3u);
    EXPECT_EQ(frames[1].find("frame")->asInt(), 4);
    const std::string pixels = fromBase64(frames[1].find("data")->asString());
    ASSERT_EQ(pixels.size(), 64u * 36 * 4);
    EXPECT_EQ(pixels.substr(5 * 4, 4), std::string("\x05\x00\x04\xFF", 4));

    const Result luma = call("video.frames", R"({"from": 99, "to": 99})");
    ASSERT_TRUE(luma) << luma.error().message;
    const std::string grey = fromBase64(luma->find("frames")->asArray()[0].find("data")->asString());
    ASSERT_EQ(grey.size(), 64u * 36);
    EXPECT_EQ(std::uint8_t(grey[63]), (77 * 99 + 29 * 63 + 128) >> 8);

    const Result small = call("video.frames", R"({"from": 0, "to": 0, "maxEdge": 32})");
    ASSERT_TRUE(small);
    EXPECT_EQ(small->find("width")->asInt(), 32);
    EXPECT_EQ(small->find("height")->asInt(), 18);
    EXPECT_EQ(fromBase64(small->find("frames")->asArray()[0].find("data")->asString()).size(), 32u * 18);
}

TEST_F(PluginFeatures, FramesWithoutSubtitlesComeFromTheBatchPathUnchanged)
{
    const char *const asks[] = {R"({"from": 2, "to": 6, "stride": 2, "maxEdge": 64, "format": "bgra"})",
                                R"({"from": 0, "to": 9, "maxEdge": 16})", R"({"from": 99, "to": 99})"};
    for (const char *ask : asks) {
        host.media.offerSmallFrames = false;
        const Result oneByOne = call("video.frames", ask);
        host.media.offerSmallFrames = true;
        const Result batched = call("video.frames", ask);
        ASSERT_TRUE(oneByOne && batched) << ask;
        EXPECT_EQ(batched->dump(), oneByOne->dump()) << ask;
    }
    ASSERT_EQ(host.media.smallAsked.size(), 6u);
    EXPECT_EQ(host.media.smallAsked[1].stride, 2);
    EXPECT_FALSE(host.media.smallAsked[1].luma);

    host.media.smallAsked.clear();
    EXPECT_TRUE(call("video.frames", R"({"from": 0, "to": 3, "subtitles": true})"));
    EXPECT_TRUE(host.media.smallAsked.empty());
    EXPECT_TRUE(host.media.lastWithSubtitles);

    host.media.smallFramesFail = true;
    const Result fallback = call("video.frames", R"({"from": 0, "to": 3})");
    ASSERT_TRUE(fallback);
    EXPECT_EQ(fallback->find("frames")->asArray().size(), 4u);
}

TEST_F(PluginFeatures, FramesKeepToTheLimits)
{
    EXPECT_EQ(code(call("video.frames", R"({"from": 5, "to": 4})")), errors::kInvalidParams);
    EXPECT_EQ(code(call("video.frames", R"({"from": 0, "to": 256})")), errors::kInvalidParams);
    EXPECT_TRUE(call("video.frames", R"({"from": 0, "to": 99, "stride": 33})"));
    EXPECT_EQ(code(call("video.frames", R"({"from": 98, "to": 100})")), errors::kUnavailable);
    host.media.videoOpen = false;
    EXPECT_FALSE(call("video.frames", R"({"from": 0, "to": 0})"));
}

TEST_F(PluginFeatures, SetKeyframesSortsThemAndWritesAGrantedFile)
{
    const Result plain = call("video.set_keyframes", R"({"frames": [30, 0, 12, 30]})");
    ASSERT_TRUE(plain) << plain.error().message;
    EXPECT_EQ(plain->find("count")->asInt(), 3);
    EXPECT_EQ(host.keyframes.set, (std::vector<std::int64_t>{0, 12, 30}));
    EXPECT_FALSE(host.keyframes.written.has_value());

    const std::string writable = api.grantFile(chains().id, "/kf/ep01_keyframes.txt", true);
    const std::string readOnly = api.grantFile(chains().id, "/kf/old.txt", false);
    const Result written = call("video.set_keyframes", R"({"frames": [5], "file": ")" + writable + R"("})");
    ASSERT_TRUE(written) << written.error().message;
    EXPECT_EQ(written->find("file")->asString(), writable);
    EXPECT_EQ(host.keyframes.written, std::optional<std::string>("/kf/ep01_keyframes.txt"));
    EXPECT_EQ(code(call("video.set_keyframes", R"({"frames": [5], "file": ")" + readOnly + R"("})")), errors::kReadOnly);
    EXPECT_EQ(code(call("video.set_keyframes", R"({"frames": [5], "file": "f99"})")), errors::kNotGranted);

    host.keyframes.problem = "No video is open.";
    EXPECT_EQ(reason(call("video.set_keyframes", R"({"frames": [5]})")), "not_set");
}

TEST_F(PluginFeatures, AnyPluginReachesWhatTheOfficialPluginsUse)
{
    std::optional<Result> ran;
    callLater("automation.run_macro", R"({"file": "fade.lua", "macro": "Fade"})", ran);
    macros.finish();
    ASSERT_TRUE(ran && *ran);
    EXPECT_TRUE(call("marks.set", R"({"marks": [{"line": 2, "colour": "success", "tooltip": "Ok"}]})"));
    EXPECT_TRUE(call("video.frames", R"({"from": 0, "to": 3})"));
    EXPECT_TRUE(call("video.set_keyframes", R"({"frames": [0, 24]})"));
}

TEST(RowMarks, ShownMergesOwnersPerLineAndClearOwnerDropsOne)
{
    application::RowMarks marks;
    std::vector<std::uint64_t> changed;
    marks.setObserver([&](application::DocumentId d) { changed.push_back(d.value); });
    const application::DocumentId a{1}, b{2};
    using application::MarkColour;
    ASSERT_TRUE(marks.set("plugin:x", "X", a, {{core::LineId{5}, MarkColour::Warning, "w"}}));
    ASSERT_TRUE(marks.set("plugin:y", "Y", a, {{core::LineId{5}, MarkColour::Danger, "d"}}));
    ASSERT_TRUE(marks.set("plugin:x", "X", b, {{core::LineId{1}, MarkColour::Accent, "a"}}));
    EXPECT_EQ(changed, (std::vector<std::uint64_t>{1, 1, 2}));
    ASSERT_EQ(marks.shown(a).at(5).size(), 2u);
    EXPECT_EQ(marks.shown(a).at(5)[1].label, "Y");
    EXPECT_EQ(marks.counts("plugin:x"), (std::map<std::uint64_t, std::size_t>{{1, 1}, {2, 1}}));

    ASSERT_TRUE(marks.set("plugin:x", "X", a, {{core::LineId{5}, MarkColour::Success, "again"}}));
    EXPECT_EQ(marks.of("plugin:x", a).at(0).tooltip, "again");

    changed.clear();
    marks.clearOwner("plugin:x");
    EXPECT_EQ(changed, (std::vector<std::uint64_t>{1, 2}));
    EXPECT_EQ(marks.shown(a).at(5).size(), 1u);
    EXPECT_TRUE(marks.shown(b).empty());
}

TEST(RowMarks, KeepOnlyForgetsClosedDocumentsAndTheLimitCountsNewLinesOnly)
{
    application::RowMarks marks;
    const application::DocumentId a{1}, b{2};
    std::vector<application::RowMark> many;
    for (std::uint64_t i = 1; i <= application::RowMarks::kMostPerDocument; ++i)
        many.push_back({core::LineId{i}, application::MarkColour::Muted, "m"});
    ASSERT_TRUE(marks.set("plugin:x", "X", a, many));
    EXPECT_TRUE(marks.set("plugin:x", "X", a, {many.front()}));
    EXPECT_FALSE(marks.set("plugin:x", "X", a, {{core::LineId{999999}, application::MarkColour::Muted, "m"}}));
    EXPECT_TRUE(marks.set("plugin:y", "Y", a, {{core::LineId{999999}, application::MarkColour::Muted, "m"}}));
    ASSERT_TRUE(marks.set("plugin:x", "X", b, {many.front()}));
    marks.keepOnly({b});
    EXPECT_TRUE(marks.shown(a).empty());
    EXPECT_EQ(marks.counts("plugin:x"), (std::map<std::uint64_t, std::size_t>{{2, 1}}));
}

namespace {

Caller other() { return Caller{"plugin:example.other", "Other", false}; }

std::string setText(const application::EditSession &session, int line, std::string_view text)
{
    return R"({"revision": )" + std::to_string(session.revision()) + R"(, "name": "Step", "edits": [{"op": "set_line", "line": )" +
           std::to_string(line) + R"(, "fields": {"text": ")" + std::string(text) + R"("}}]})";
}

}

TEST_F(PluginFeatures, RunMacroTakesTheDialogsControlsInPlaceOfAKey)
{
    std::optional<Result> out;
    callLater("automation.run_macro", R"({"file": "fade.lua", "macro": "Fade",
        "answers": [{"controls": [{"kind": "intedit", "name": "n"}, {"kind": "dropdown", "name": "mode"}],
                     "values": {"n": 3, "mode": "fast"}, "button": "OK"}]})",
              out);
    ASSERT_EQ(macros.requests.size(), 1u);
    const DialogAnswer &answer = macros.requests[0].answers.at(0);
    EXPECT_TRUE(answer.key.empty());
    ASSERT_EQ(answer.controls.size(), 2u);
    EXPECT_EQ(answer.controls[0].kind, "intedit");
    EXPECT_EQ(answer.controls[0].name, "n");
    EXPECT_EQ(answer.controls[1].kind, "dropdown");
    EXPECT_EQ(answer.controls[1].name, "mode");
}

TEST_F(PluginFeatures, AnAnswerNeedsAKeyOrControls)
{
    EXPECT_EQ(code(call("automation.run_macro", R"({"file": "fade.lua", "macro": "Fade",
        "answers": [{"values": {}}]})")),
              errors::kInvalidParams);
    EXPECT_TRUE(macros.requests.empty());
    std::optional<Result> out;
    callLater("automation.run_macro", R"({"file": "fade.lua", "macro": "Fade",
        "answers": [{"key": "0123456789abcdef", "values": {},
                     "controls": [{"kind": "dropdown", "name": "a", "items": ["x"], "label": "", "min": 1}]}]})",
              out);
    ASSERT_EQ(macros.requests.size(), 1u);
    EXPECT_EQ(macros.requests[0].answers.at(0).key, "0123456789abcdef");
}

TEST_F(PluginFeatures, MacroRanGivesEachDialogsControlsToAskAgain)
{
    std::vector<Event> heard;
    api.subscribe(chains(), {"macro.ran"}, [&](const Event &e) { heard.push_back(e); });
    DialogAnswer dialog{"0123456789abcdef", {{"n", 3}, {"mode", std::string("fast")}, {"on", true}}, "OK", {}};
    dialog.controls = {DialogControlInfo{"n", "intedit", "", "How many", {}, 1.0, 10.0, std::nullopt},
                       DialogControlInfo{"mode", "dropdown", "", "", {"fast", "slow"}, {}, {}, {}},
                       DialogControlInfo{"on", "checkbox", "Keep it", "", {}, {}, {}, {}},
                       DialogControlInfo{"f", "floatedit", "", "", {}, std::nullopt, 2.5, 0.5}};
    api.macroRan(*host.workspace().editingTarget(), "fade.lua", "Fade", "applied", {dialog});
    ASSERT_EQ(heard.size(), 1u);
    const Json &controls = *heard[0].data.find("dialogs")->asArray().at(0).find("controls");
    ASSERT_EQ(controls.asArray().size(), 4u);
    const Json &n = controls.asArray()[0];
    EXPECT_EQ(n.find("kind")->asString(), "intedit");
    EXPECT_EQ(n.find("hint")->asString(), "How many");
    EXPECT_EQ(n.find("min")->asNumber(), 1.0);
    EXPECT_EQ(n.find("max")->asNumber(), 10.0);
    EXPECT_EQ(n.find("step"), nullptr);
    const Json &mode = controls.asArray()[1];
    ASSERT_EQ(mode.find("items")->asArray().size(), 2u);
    EXPECT_EQ(mode.find("items")->asArray()[1].asString(), "slow");
    EXPECT_EQ(controls.asArray()[2].find("label")->asString(), "Keep it");
    const Json &f = controls.asArray()[3];
    EXPECT_EQ(f.find("min"), nullptr);
    EXPECT_EQ(f.find("step")->asNumber(), 0.5);
}

TEST_F(PluginFeatures, AGroupMakesThePluginsStepsOneUndoStep)
{
    host.api = &api;
    auto *session = host.target();
    const auto before = session->historySize();
    ASSERT_TRUE(call("document.group_begin", R"({"name": "Clean up"})"));
    ASSERT_TRUE(call("document.apply", setText(*session, 1, "a")));
    ASSERT_TRUE(call("document.apply", setText(*session, 2, "b")));
    ASSERT_TRUE(call("document.apply", setText(*session, 3, "c")));
    const Result ended = call("document.group_end", "{}");
    ASSERT_TRUE(ended) << ended.error().message;
    EXPECT_EQ(ended->find("steps")->asInt(), 3);
    EXPECT_EQ(session->historySize(), before + 1);
    EXPECT_EQ(session->history().back().name, "Chains: Clean up");
    ASSERT_TRUE(session->undo());
    EXPECT_EQ(session->historySize(), before + 1);
    EXPECT_EQ(session->historyCursor(), before - 1);
}

TEST_F(PluginFeatures, AGroupTheCommandLeftOpenEndsWhenTheCommandReturnsAndUndoesAsOne)
{
    host.api = &api;
    auto *session = host.target();
    const auto before = session->historyCursor();
    ASSERT_TRUE(call("document.group_begin", R"({"name": "Chain"})"));
    ASSERT_TRUE(call("document.apply", setText(*session, 1, "a")));
    ASSERT_TRUE(call("commands.run", R"({"command": "GLOBAL_SAVE_SUBS"})"));
    ASSERT_TRUE(call("document.apply", setText(*session, 2, "b")));
    api.endGroup(chains().id);
    EXPECT_EQ(code(call("document.group_end", "{}")), errors::kInvalidParams);
    EXPECT_EQ(session->history().back().name, "Chains: Chain");
    ASSERT_TRUE(call("commands.run", R"({"command": "GLOBAL_UNDO"})"));
    EXPECT_EQ(session->historyCursor(), before);
}

TEST_F(PluginFeatures, SomeoneElsesStepEndsTheGroupAtThePluginsLastStep)
{
    host.api = &api;
    auto *session = host.target();
    const auto start = session->historySize();
    ASSERT_TRUE(call("document.group_begin", R"({"name": "Chain"})"));
    ASSERT_TRUE(call("document.apply", setText(*session, 1, "a")));
    ASSERT_TRUE(call("document.apply", setText(*session, 2, "b")));
    ASSERT_TRUE(session->run(application::Command{"Typed", session->revision(), {core::LineId{3}}, [](core::Document &d) {
        return d.setLineText(core::LineId{3}, u8"user");
    }}));
    api.documentChanged(*host.workspace().editingTarget());
    ASSERT_TRUE(call("document.apply", setText(*session, 1, "after")));
    EXPECT_EQ(code(call("document.group_end", "{}")), errors::kInvalidParams);
    const auto history = session->history();
    ASSERT_EQ(history.size(), start + 3);
    EXPECT_EQ(history[start].name, "Chains: Chain");
    EXPECT_EQ(history[start + 1].name, "Typed");
    EXPECT_EQ(history[start + 2].name, "Chains: Step");
}

TEST_F(PluginFeatures, GroupsDontNest)
{
    ASSERT_TRUE(call("document.group_begin", R"({"name": "One"})"));
    EXPECT_EQ(code(call("document.group_begin", R"({"name": "Two"})")), errors::kInvalidParams);
    EXPECT_EQ(code(call("document.group_begin", R"({"name": "Mine"})", other())), errors::kBusy);
    ASSERT_TRUE(call("document.group_end", "{}"));
    EXPECT_TRUE(call("document.group_begin", R"({"name": "Mine"})", other()));
}

TEST_F(PluginFeatures, GroupsAreForPluginsOnly)
{
    for (const Caller &caller : {aiCaller(), Caller{"mcp:c", "C"}})
        EXPECT_EQ(code(call("document.group_begin", R"({"name": "x"})", caller)), errors::kNotGranted) << caller.id;
    EXPECT_EQ(code(call("document.group_end", "{}")), errors::kInvalidParams);
}

TEST_F(PluginFeatures, APluginCommandWhoseConditionsFailIsListedDisabledAndRefused)
{
    PluginCommand &count = host.fakePlugins.installed[0].commands[0];
    count.enabled = false;
    count.disabledReason = "Needs a selection";
    const Result listed = call("commands.list", R"({"query": "word-count"})");
    ASSERT_TRUE(listed);
    const Json &entry = listed->find("commands")->asArray().at(0);
    EXPECT_FALSE(entry.find("enabled")->asBool());
    EXPECT_EQ(entry.find("disabledReason")->asString(), "Needs a selection");

    host.fakePlugins.nextRun = PluginRun::Disabled;
    for (const auto &[operation, params] :
         {std::pair{"commands.run", R"({"command": "plugin.org.example.word-count.count"})"},
          std::pair{"plugins.run", R"({"plugin": "org.example.word-count", "command": "count"})"}}) {
        const Result refused = call(operation, params);
        EXPECT_EQ(code(refused), errors::kRefused) << operation;
        EXPECT_EQ(reason(refused), "disabled") << operation;
        EXPECT_EQ(refused.error().message, "Needs a selection") << operation;
    }
}

TEST_F(PluginFeatures, AHandlerLearnsWhetherAnAiOrAnotherCallerRanIt)
{
    ASSERT_TRUE(call("commands.run", R"({"command": "plugin.org.example.word-count.count"})"));
    Caller ai{"ai:agent", "Hikari AI", false};
    ai.reviewed = true;
    ASSERT_TRUE(call("plugins.run", R"({"plugin": "org.example.word-count", "command": "count"})", ai));
    EXPECT_EQ(host.fakePlugins.vias, (std::vector<std::string>{"api", "ai"}));
}

TEST_F(PluginFeatures, StatusItemsChangeOnlyForTheirPlugin)
{
    const Caller wordCount{"plugin:org.example.word-count", "Word count", false};
    const Result set = call("status_items.set", R"({"item": "words", "text": "12 words", "tone": "warning"})", wordCount);
    ASSERT_TRUE(set) << set.error().message;
    EXPECT_EQ(set->find("item")->asString(), "words");
    ASSERT_EQ(host.fakePlugins.statusChanges.size(), 1u);
    const StatusItemChange &change = host.fakePlugins.statusChanges[0];
    EXPECT_EQ(change.text, "12 words");
    EXPECT_EQ(change.tone, "warning");
    EXPECT_FALSE(change.icon);
    EXPECT_FALSE(change.visible);

    EXPECT_EQ(code(call("status_items.set", R"({"item": "lines"})", wordCount)), errors::kNotFound);
    EXPECT_EQ(code(call("status_items.set", R"({"item": "words"})", Caller{"ai:agent", "Hikari AI", false})),
              errors::kNotGranted);
    EXPECT_EQ(code(call("status_items.set", R"({"item": "words", "tone": "loud"})", wordCount)), errors::kInvalidParams);
}

TEST_F(PluginFeatures, ProblemsListFiltersByLinesSourceSeverityAndDropsStale)
{
    const auto revision = [&] { return std::to_string(host.target()->revision()); };
    const Caller other{"plugin:example.other", "Other", false};
    ASSERT_TRUE(call("problems.set", R"({"revision": )" + revision() + R"(, "problems": [
        {"line": 3, "from": 0, "to": 3, "severity": "warning", "message": "L3 warn"},
        {"line": 1, "from": 5, "to": 10, "severity": "error", "message": "L1 late"},
        {"line": 1, "from": 0, "to": 5, "severity": "info", "message": "L1 early"}]})"));
    ASSERT_TRUE(call("problems.set", R"({"revision": )" + revision() + R"(, "problems": [
        {"line": 2, "severity": "hint", "message": "L2 hint"},
        {"line": 3, "from": 2, "to": 5, "severity": "error", "message": "L3 err"}]})", other));

    const Result filtered = call("problems.list", R"({"lines": [3, 1], "severity": "warning"})", aiCaller());
    ASSERT_TRUE(filtered) << filtered.error().message;
    const Json::Array &items = filtered->find("problems")->asArray();
    ASSERT_EQ(items.size(), 3u);
    EXPECT_EQ(items[0].find("message")->asString(), "L1 late");
    EXPECT_EQ(items[1].find("message")->asString(), "L3 warn");
    EXPECT_EQ(items[2].find("message")->asString(), "L3 err");

    const Result bySource = call("problems.list", R"({"lines": [2, 3], "source": "example.other"})", aiCaller());
    ASSERT_TRUE(bySource) << bySource.error().message;
    const Json::Array &otherItems = bySource->find("problems")->asArray();
    ASSERT_EQ(otherItems.size(), 2u);
    EXPECT_EQ(otherItems[0].find("message")->asString(), "L2 hint");
    EXPECT_EQ(otherItems[1].find("message")->asString(), "L3 err");

    ASSERT_TRUE(host.target()->editDraftText(core::LineId{1}, u8"Changed line 1"));
    ASSERT_TRUE(host.target()->commitDraft());
    const Result afterEdit = call("problems.list", R"({"lines": [1, 3]})", aiCaller());
    ASSERT_TRUE(afterEdit) << afterEdit.error().message;
    const Json::Array &kept = afterEdit->find("problems")->asArray();
    ASSERT_EQ(kept.size(), 2u);
    EXPECT_EQ(kept[0].find("message")->asString(), "L3 warn");
    EXPECT_EQ(kept[1].find("message")->asString(), "L3 err");
}

TEST_F(PluginFeatures, ProblemsListDoesNotWalkAllDocumentLines)
{
    const auto revision = std::to_string(host.target()->revision());
    const Caller other{"plugin:example.other", "Other", false};
    ASSERT_TRUE(call("problems.set",
                     R"({"revision": )" + revision +
                         R"(, "problems": [{"line": 2, "severity": "warning", "message": "L2 warn"}]})",
                     other));

    const std::uint64_t before = core::counters::documentLinesCalls.load(std::memory_order_relaxed);
    const Result listed = call("problems.list", R"({"lines": [2], "source": "example.other"})", aiCaller());
    const std::uint64_t calls = core::counters::documentLinesCalls.load(std::memory_order_relaxed) - before;
    ASSERT_TRUE(listed) << listed.error().message;
    ASSERT_EQ(listed->find("problems")->asArray().size(), 1u);
    EXPECT_EQ(calls, 0u);
}
