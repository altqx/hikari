// HIKARI_UPDATE_KARAOKE_GOLDENS=1 rewrites the goldens from the unchanged 3.2.2 script and upstream karaOK,
// and the departures' goldens from the built-in.
#include "hikari/application/automation_registry.h"
#include "hikari/application/automation.h"
#include "hikari/application/edit_session.h"
#include "hikari/application/karaoke_presets.h"
#include "hikari/application/karaoke_templates.h"
#include "hikari/application/macro_transaction.h"
#include "hikari/application/node_effects.h"
#include "hikari/application/node_graph_editing.h"
#include "hikari/backends/lua_node_helper.h"
#include "hikari/backends/lua_script_host.h"
#include "hikari/core/ass_load.h"
#include "hikari/core/ass_save.h"
#include "karaoke_marks.h"
#include "fake_text_measure.h"

#include <QCoreApplication>
#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <gtest/gtest.h>

#include <algorithm>
#include <cstring>
#include <functional>
#include <optional>
#include <set>
#include <string>
#include <vector>

using hikari::application::HostService;
using hikari::application::HostServiceReply;
using hikari::application::HostServiceRequest;
using hikari::application::KaraokePreset;
using hikari::backends::LuaScriptHost;

namespace {

bool waitFor(const std::function<bool()> &done, int ms = 50'000)
{
    QElapsedTimer t;
    t.start();
    while (!done() && t.elapsed() < ms)
        QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
    return done();
}

QString presetDir()
{
    return QStringLiteral(HIKARI_KARAOKE_PRESETS);
}

QString fixtureDir()
{
    return QStringLiteral(HIKARI_KARAOKE_PRESET_FIXTURES);
}

QString pristineScript()
{
    return QStringLiteral(HIKARI_KARAOKE_CORPUS) + QStringLiteral("/kara-templater-aegisub-3.2.2.lua");
}

QString karaOKDir()
{
    return QStringLiteral(HIKARI_KARAOKE_CORPUS) + QStringLiteral("/karaok");
}

QString upstreamKaraOK()
{
    return karaOKDir() + QStringLiteral("/kara-templater-karaok.lua");
}

QString bundledScript()
{
    return QString::fromUtf8(hikari::application::kBuiltinKaraokeTemplater);
}

std::vector<std::byte> readBytes(const QString &path)
{
    QFile f(path);
    if (!f.open(QIODevice::ReadOnly))
        return {};
    const QByteArray data = f.readAll();
    std::vector<std::byte> out(static_cast<std::size_t>(data.size()));
    std::memcpy(out.data(), data.constData(), out.size());
    return out;
}

std::string textOf(const std::vector<std::byte> &bytes)
{
    return std::string(reinterpret_cast<const char *>(bytes.data()), bytes.size());
}

std::vector<std::byte> bytesOf(const std::string &text)
{
    std::vector<std::byte> out(text.size());
    std::memcpy(out.data(), text.data(), text.size());
    return out;
}

std::string narrow(const std::u8string &s)
{
    return std::string(s.begin(), s.end());
}

struct Preset {
    QString file;
    KaraokePreset preset;
};

std::vector<Preset> presets()
{
    std::vector<Preset> out;
    for (const QString &name : QDir(presetDir()).entryList({QStringLiteral("*.ass")}, QDir::Files, QDir::Name)) {
        const auto preset = hikari::application::readKaraokePreset(readBytes(presetDir() + QLatin1Char('/') + name));
        EXPECT_TRUE(preset.has_value()) << name.toStdString();
        if (preset)
            out.push_back({name, *preset});
    }
    return out;
}

std::vector<Preset> presets(bool karaOK)
{
    std::vector<Preset> out;
    std::ranges::copy_if(presets(), std::back_inserter(out), [&](const Preset &p) { return p.preset.karaOK == karaOK; });
    return out;
}

std::vector<std::byte> fixtureWith(const KaraokePreset &preset, const QString &fixture = QStringLiteral("fixture.ass"))
{
    std::string text = textOf(readBytes(fixtureDir() + QLatin1Char('/') + fixture));
    std::string lines;
    for (const auto &l : preset.lines)
        lines += "Comment: " + std::to_string(l.layer) + ",0:00:00.00,0:00:00.00,Romaji,,0,0,0," + narrow(l.effect) +
                 "," + narrow(l.text) + "\n";
    const auto at = text.find("Dialogue: ");
    EXPECT_NE(at, std::string::npos);
    text.insert(at, lines);
    return bytesOf(text);
}

QString goldenOf(const QString &preset, const QString &suffix = QStringLiteral(".out.ass"))
{
    return fixtureDir() + QLatin1Char('/') + QFileInfo(preset).completeBaseName() + suffix;
}

constexpr char kAll[] = "Apply karaoke template";
constexpr char kUpstreamKaraOKApply[] = "Apply karaoke template (modded with furigana)";
constexpr char kSelected[] = "Apply karaoke template to selected lines";

class KaraokePresets : public ::testing::Test {
protected:
    static void SetUpTestSuite()
    {
        static int argc = 1;
        static char name[] = "karaoke_presets_tests";
        static char *argv[] = {name, nullptr};
        if (!QCoreApplication::instance())
            new QCoreApplication(argc, argv);
    }

    std::unique_ptr<LuaScriptHost> load(const QString &script)
    {
        const QString shipped = QStringLiteral(HIKARI_LUA_INCLUDE);
        const QString includes =
            script == upstreamKaraOK() ? shipped + QLatin1Char('\n') + karaOKDir() + QStringLiteral("/include") : shipped;
        auto host = std::make_unique<LuaScriptHost>(QStringLiteral(HIKARI_LUA_HELPER), script, includes);
        host->setServiceHandler([](const HostServiceRequest &r, LuaScriptHost::ServiceReply reply) {
            reply(hikari::test::fakeMeasureReply(r));
        });
        QObject::connect(host.get(), &LuaScriptHost::logged, [this](const QString &t) { log << t; });
        QObject::connect(host.get(), &LuaScriptHost::finished,
                         [this](LuaScriptHost::RunOutcome o, const QString &) { outcome = o; });
        host->load();
        waitFor([&] { return host->state() != LuaScriptHost::State::Loading; });
        return host;
    }

    bool apply(hikari::application::EditSession &session, const QString &script, const std::string &macroName)
    {
        auto host = load(script);
        if (host->state() != LuaScriptHost::State::Ready) {
            ADD_FAILURE() << host->lastError().toStdString();
            return false;
        }
        int index = -1;
        for (std::size_t i = 0; i < host->info().macros.size(); ++i)
            if (host->info().macros[i].name == macroName)
                index = static_cast<int>(i);
        const auto snapshot = hikari::application::snapshotForMacro(session);
        outcome.reset();
        log.clear();
        if (index < 0 || !snapshot || !host->run(index, *snapshot))
            return false;
        if (!waitFor([&] { return outcome.has_value(); }) || *outcome != LuaScriptHost::RunOutcome::Ok ||
            !host->lastResult()) {
            ADD_FAILURE() << "the run failed: " << log.join(QString()).toStdString();
            return false;
        }
        report = QJsonDocument::fromJson(QByteArray::fromStdString(host->lastResult()->report)).object();
        return hikari::application::applyMacroResult(session, *snapshot, *host->lastResult(), macroName).has_value();
    }

    std::string templated(const std::vector<std::byte> &bytes, const QString &script)
    {
        hikari::application::EditSession session(hikari::core::loadAss(bytes).document);
        if (!apply(session, script, script == upstreamKaraOK() ? kUpstreamKaraOKApply : kAll))
            return {};
        return textOf(hikari::core::encodeAss(hikari::test::withoutKaraokeMarks(session.document())));
    }

    std::optional<LuaScriptHost::RunOutcome> outcome;
    QStringList log;
    QJsonObject report;
};

TEST_F(KaraokePresets, TenPresetsReadWithTitlesAndDescriptions)
{
    const auto all = presets();
    EXPECT_GE(all.size(), 10u);
    std::set<std::u8string> titles;
    for (const auto &[file, preset] : all) {
        SCOPED_TRACE(file.toStdString());
        EXPECT_TRUE(titles.insert(preset.title).second) << "two presets are called " << narrow(preset.title);
        EXPECT_FALSE(preset.description.empty());
        EXPECT_FALSE(preset.lines.empty());
    }
}

TEST_F(KaraokePresets, OnlyTemplateAndCodeCommentsMakeAPreset)
{
    const std::string head = "[Script Info]\nTitle: T\nDescription: D\n\n[Events]\nFormat: Layer, Start, End, Style, "
                             "Name, MarginL, MarginR, MarginV, Effect, Text\n";
    const auto read = [&](const std::string &events) {
        return hikari::application::readKaraokePreset(bytesOf(head + events));
    };
    const auto ok = read("Comment: 1,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\b1}\n"
                         "Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,code once,x = 1\n");
    ASSERT_TRUE(ok.has_value());
    ASSERT_EQ(ok->lines.size(), 2u);
    EXPECT_EQ(ok->lines[0].layer, 1);
    EXPECT_EQ(ok->lines[0].effect, u8"template syl");
    EXPECT_EQ(ok->lines[0].text, u8"{\\b1}");
    EXPECT_EQ(ok->lines[1].effect, u8"code once");
    EXPECT_EQ(ok->title, u8"T");
    EXPECT_EQ(ok->description, u8"D");
    EXPECT_FALSE(read(""));
    EXPECT_FALSE(read("Dialogue: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\b1}\n"));
    EXPECT_FALSE(read("Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,karaoke,{\\k10}a\n"));
    EXPECT_FALSE(read("Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,templates syl,{\\b1}\n"));
    EXPECT_FALSE(hikari::application::readKaraokePreset(
        bytesOf("[Script Info]\nTitle: T\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, "
                "MarginV, Effect, Text\nComment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,x\n")));
}

TEST_F(KaraokePresets, EachStockPresetGeneratesItsGolden)
{
    const bool update = qEnvironmentVariableIsSet("HIKARI_UPDATE_KARAOKE_GOLDENS");
    for (const auto &[file, preset] : presets(false)) {
        SCOPED_TRACE(file.toStdString());
        const auto input = fixtureWith(preset);
        const std::string reference = templated(input, pristineScript());
        ASSERT_FALSE(reference.empty());
        if (update) {
            QFile out(goldenOf(file));
            ASSERT_TRUE(out.open(QIODevice::WriteOnly));
            out.write(reference.data(), static_cast<qint64>(reference.size()));
        }
        EXPECT_EQ(reference, textOf(readBytes(goldenOf(file))))
            << "the unchanged 2.1.7 script no longer gives the golden output";

        hikari::application::EditSession session(hikari::core::loadAss(input).document);
        ASSERT_TRUE(apply(session, bundledScript(), kAll));
        EXPECT_EQ(textOf(hikari::core::encodeAss(hikari::test::withoutKaraokeMarks(session.document()))), reference);
        EXPECT_EQ(report.value(QStringLiteral("problems")).toInt(-1), 0) << log.join(QString()).toStdString();
        int generated = 0;
        for (const auto *l : session.document().lines()) {
            if (l->comment || l->effect != u8"fx")
                continue;
            ++generated;
            EXPECT_EQ(l->style, u8"Romaji");
            EXPECT_EQ(l->text.find(u8'$'), std::u8string::npos) << narrow(l->text);
            EXPECT_EQ(l->text.find(u8'!'), std::u8string::npos) << narrow(l->text);
        }
        EXPECT_GT(generated, 0);
        EXPECT_EQ(report.value(QStringLiteral("generated")).toInt(), generated);
    }
}

std::vector<std::string> generatedLines(const std::string &file)
{
    std::vector<std::string> out;
    std::size_t at = 0;
    while (at < file.size()) {
        std::size_t end = file.find('\n', at);
        if (end == std::string::npos)
            end = file.size();
        std::string line = file.substr(at, end - at);
        if (!line.empty() && line.back() == '\r')
            line.pop_back();
        if (line.starts_with("Dialogue: ") && line.find(",fx,") != std::string::npos)
            out.push_back(std::move(line));
        at = end + 1;
    }
    return out;
}

TEST_F(KaraokePresets, ExportedPresetGraphsGiveTheGoldensThroughTheStockTemplater)
{
    const auto all = presets(false);
    for (const auto &[file, templatePreset] : all) {
        SCOPED_TRACE(file.toStdString());
        const auto graphs = hikari::application::nodeGraphPresets();
        const auto preset = std::ranges::find(graphs, file.toStdString(), [](const auto &p) { return std::string(p.templateFile); });
        ASSERT_NE(preset, graphs.end()) << "no graph for this KE3 preset";
        const auto graph = hikari::application::parseGraph(preset->graph);
        ASSERT_TRUE(graph.has_value());
        const auto lines = hikari::application::exportTemplateLines(*graph, u8"preset");
        ASSERT_TRUE(lines.has_value()) << (lines ? "" : lines.error().front().node + " " + lines.error().front().message);
        KaraokePreset exported;
        for (const auto &l : *lines)
            exported.lines.push_back({l.layer, l.effect, l.text});
        exported.lines.resize(std::max(exported.lines.size(), templatePreset.lines.size()));
        const std::vector<std::string> golden = generatedLines(textOf(readBytes(goldenOf(file))));
        EXPECT_FALSE(golden.empty());
        EXPECT_EQ(generatedLines(templated(fixtureWith(exported), pristineScript())), golden);
        EXPECT_EQ(generatedLines(templated(fixtureWith(exported), bundledScript())), golden) << "the built-in templater";
    }
}

class FakeMeasure : public hikari::application::TextMeasurePort {
public:
    std::optional<hikari::application::TextExtents> measure(const std::vector<std::string> &style,
                                                            const std::string &text) override
    {
        hikari::application::HostServiceReply r;
        hikari::test::appendFakeExtents(r, style, text);
        return hikari::application::TextExtents{r.numbers[0], r.numbers[1], r.numbers[2], r.numbers[3]};
    }
};

struct NodeExample {
    std::string_view example;
    std::vector<std::pair<std::u8string, std::u8string>> templates;
};

TEST_F(KaraokePresets, NodeExamplesGiveTheLinesOfTheirStockTemplates)
{
    const std::string karaoke =
        R"(Dialogue: 0,0:00:13.00,0:00:16.00,Romaji,,0,0,0,,{\k40}ha{\k20}#{\k0}#{\k30}na{\k25\-paint}bi{\k15}#{\k35}ga{\k0} {\k30\-cloud}ru{\k20}#{\k10}yo)"
        "\n"
        R"(Dialogue: 0,0:00:17.00,0:00:19.00,Romaji,,0,0,0,,{\-cloud\k30}ku{\k30}mo {\k20\-paint}no{\k10}#{\k40}i)"
        "\n";
    const NodeExample examples[] = {
        {"highlight-flashes",
         {{u8"template syl noblank multi", u8R"({\an5\pos($center,$middle)\1a&HFF&\t($start,$end,\bord5\3a&HFF&)})"}}},
        {"paint-and-cloud",
         {{u8"template syl noblank fx paint", u8R"({\an5\pos($x,$y)\1c&H0000FF&\t($start,$end,\1c&HFFFFFF&)})"},
          {u8"template syl noblank fx cloud", u8R"({\an5\move($x,$y,$x,!$y-20!,$start,$end)\blur2})"},
          {u8"code syl", u8R"(fxgroup.plain = (syl.inline_fx == ""))"},
          {u8"template syl noblank fxgroup plain", u8R"({\an5\pos($x,$y)})"}}},
    };
    const auto graphs = hikari::application::nodeGraphPresets();
    for (const NodeExample &example : examples) {
        SCOPED_TRACE(std::string(example.example));
        const auto preset = std::ranges::find(graphs, example.example, &hikari::application::NodeGraphPreset::example);
        ASSERT_NE(preset, graphs.end());
        const auto graph = hikari::application::parseGraph(preset->graph);
        ASSERT_TRUE(graph.has_value());

        KaraokePreset stock;
        for (const auto &[effect, text] : example.templates)
            stock.lines.push_back({0, effect, text});
        const std::string input = textOf(fixtureWith(stock)) + karaoke;
        const std::vector<std::string> expected = generatedLines(templated(bytesOf(input), pristineScript()));
        ASSERT_GT(expected.size(), 10u);
        EXPECT_EQ(generatedLines(templated(bytesOf(input), bundledScript())), expected)
            << "the built-in templater";

        KaraokePreset graphLine;
        const std::string json = hikari::application::graphText(*graph);
        graphLine.lines.push_back({0, u8"graph example", std::u8string(json.begin(), json.end())});
        const auto doc = hikari::core::loadAss(bytesOf(textOf(fixtureWith(graphLine)) + karaoke)).document;
        FakeMeasure measure;
        hikari::application::NodeEffectOptions options;
        options.measure = &measure;
        const auto run = hikari::application::runDocumentGraph(doc, hikari::application::documentGraphs(doc).front().line,
                                                               options);
        ASSERT_TRUE(run.has_value());
        EXPECT_TRUE(run->problems.empty());
        std::vector<std::string> lines;
        for (const auto &line : run->lines) {
            std::string text = narrow(hikari::core::legacy::assLineText(line));
            text.replace(text.find(",fx example,"), 12, ",fx,");
            lines.push_back(std::move(text));
        }
        EXPECT_EQ(lines, expected);

        const auto exported = hikari::application::exportTemplateLines(*graph, u8"example");
        ASSERT_TRUE(exported.has_value()) << exported.error().front().node << " " << exported.error().front().message;
        KaraokePreset round;
        for (const auto &l : *exported)
            round.lines.push_back({l.layer, l.effect, l.text});
        const std::string exportedInput = textOf(fixtureWith(round)) + karaoke;
        EXPECT_EQ(generatedLines(templated(bytesOf(exportedInput), pristineScript())), expected) << "exported";
        EXPECT_EQ(generatedLines(templated(bytesOf(exportedInput), bundledScript())), expected) << "exported, built in";
    }
}

std::string inKaraOKMode(std::string file)
{
    const auto at = file.find("[Script Info]");
    EXPECT_NE(at, std::string::npos);
    file.insert(file.find('\n', at) + 1, "Karaoke Templater: karaOK\n");
    return file;
}

TEST_F(KaraokePresets, KaraOKExportsGiveTheNodeEngineLinesOfAKaraOKFile)
{
    const std::string karaoke =
        R"(Dialogue: 0,0:00:13.00,0:00:16.00,Romaji,,0,0,0,,{\k40}ha{\k20}#{\k0}#{\k30}na{\k25\-paint}bi{\k15}#{\k35}ga{\k0} {\k30\-cloud}ru{\k20}#{\k10}yo)"
        "\n";
    int compared = 0;
    for (const auto &preset : hikari::application::nodeGraphPresets()) {
        SCOPED_TRACE(std::string(preset.templateFile.empty() ? preset.example : preset.templateFile));
        const auto graph = hikari::application::parseGraph(preset.graph);
        ASSERT_TRUE(graph.has_value());
        const auto exported =
            hikari::application::exportTemplateLines(*graph, u8"preset", hikari::application::TemplateFormat::KaraOK);
        if (!exported)
            continue;
        KaraokePreset graphLine;
        const std::string json = hikari::application::graphText(*graph);
        graphLine.lines.push_back({0, u8"graph preset", std::u8string(json.begin(), json.end())});
        graphLine.lines.resize(std::max(graphLine.lines.size(), exported->size()));
        const auto doc =
            hikari::core::loadAss(bytesOf(inKaraOKMode(textOf(fixtureWith(graphLine))) + karaoke)).document;
        FakeMeasure measure;
        hikari::application::NodeEffectOptions options;
        options.measure = &measure;
        const auto run = hikari::application::runDocumentGraph(doc, hikari::application::documentGraphs(doc).front().line,
                                                               options);
        ASSERT_TRUE(run.has_value());
        EXPECT_TRUE(run->problems.empty());
        std::vector<std::string> lines;
        for (const auto &line : run->lines) {
            std::string text = narrow(hikari::core::legacy::assLineText(line));
            text.replace(text.find(",fx preset,"), 11, ",fx,");
            lines.push_back(std::move(text));
        }
        ASSERT_FALSE(lines.empty());

        KaraokePreset round;
        for (const auto &l : *exported)
            round.lines.push_back({l.layer, l.effect, l.text});
        const std::string input = inKaraOKMode(textOf(fixtureWith(round))) + karaoke;
        EXPECT_EQ(generatedLines(templated(bytesOf(input), bundledScript())), lines);
        ++compared;
    }
    EXPECT_GE(compared, 10);
}

TEST_F(KaraokePresets, ScaledStylesKeepTheirScale)
{
    const struct {
        QString file;
        std::vector<std::u8string> scales;
    } cases[] = {
        {QStringLiteral("04-scale-pop.ass"), {u8"\\fscx104\\fscy156\\1c", u8"\\fscx80\\fscy120)"}},
        {QStringLiteral("08-echo.ass"), {u8"\\fscx144\\fscy216\\alpha"}},
    };
    const auto all = presets();
    for (const auto &c : cases) {
        SCOPED_TRACE(c.file.toStdString());
        const auto preset = std::ranges::find(all, c.file, &Preset::file);
        ASSERT_NE(preset, all.end());
        std::string text = textOf(fixtureWith(preset->preset));
        const std::string style =
            "Style: Romaji,Arial,48,&H00FFFFFF,&H00FF8C3C,&H00202020,&H80000000,0,0,0,0,100,100,";
        const auto at = text.find(style);
        ASSERT_NE(at, std::string::npos);
        text.replace(at + style.size() - 8, 8, "80,120,");
        const std::string reference = templated(bytesOf(text), pristineScript());
        hikari::application::EditSession session(hikari::core::loadAss(bytesOf(text)).document);
        ASSERT_TRUE(apply(session, bundledScript(), kAll));
        EXPECT_EQ(textOf(hikari::core::encodeAss(hikari::test::withoutKaraokeMarks(session.document()))), reference);
        int scaled = 0;
        for (const auto *l : session.document().lines()) {
            if (l->comment || l->effect != u8"fx" || l->text.find(u8"\\fsc") == std::u8string::npos)
                continue;
            ++scaled;
            for (const auto &scale : c.scales)
                EXPECT_NE(l->text.find(scale), std::u8string::npos) << narrow(l->text);
        }
        EXPECT_GT(scaled, 0);
    }
}

QString fixtureFor(const KaraokePreset &preset)
{
    return preset.karaOK ? QStringLiteral("fixture-karaok.ass") : QStringLiteral("fixture.ass");
}

const std::set<std::pair<QString, QString>> kKaraOKDepartures = {
    {QStringLiteral("11-word-pop.ass"), QStringLiteral("fixture-karaok.ass")},
    {QStringLiteral("11-word-pop.ass"), QStringLiteral("fixture-thai.ass")},
    {QStringLiteral("12-word-wipe.ass"), QStringLiteral("fixture-karaok.ass")},
    {QStringLiteral("12-word-wipe.ass"), QStringLiteral("fixture-thai.ass")},
    {QStringLiteral("13-letter-cascade.ass"), QStringLiteral("fixture-thai.ass")},
    {QStringLiteral("14-letter-shimmer.ass"), QStringLiteral("fixture-thai.ass")},
    {QStringLiteral("15-furigana-rise.ass"), QStringLiteral("fixture-karaok.ass")},
    {QStringLiteral("19-line-gradient.ass"), QStringLiteral("fixture-thai.ass")},
    {QStringLiteral("20-thai-fade.ass"), QStringLiteral("fixture-thai.ass")},
};

TEST_F(KaraokePresets, KaraOKPresetsGiveUpstreamKaraOKsLinesOrADeparture)
{
    const bool update = qEnvironmentVariableIsSet("HIKARI_UPDATE_KARAOKE_GOLDENS");
    const auto all = presets(true);
    EXPECT_EQ(all.size(), 10u);
    for (const auto &[file, preset] : all)
        for (const QString fixture : {QStringLiteral("fixture-karaok.ass"), QStringLiteral("fixture-thai.ass")}) {
            SCOPED_TRACE(file.toStdString() + " on " + fixture.toStdString());
            const auto input = fixtureWith(preset, fixture);
            const QString golden = goldenOf(file, fixture == u"fixture-thai.ass" ? QStringLiteral(".thai.out.ass")
                                                                                 : QStringLiteral(".out.ass"));
            const bool departure = kKaraOKDepartures.contains({file, fixture});
            const std::string upstream = templated(input, upstreamKaraOK());
            ASSERT_FALSE(upstream.empty());
            hikari::application::EditSession session(hikari::core::loadAss(input).document);
            ASSERT_TRUE(apply(session, bundledScript(), kAll));
            EXPECT_EQ(report.value(QStringLiteral("problems")).toInt(-1), 0) << log.join(QString()).toStdString();
            const std::string builtIn =
                textOf(hikari::core::encodeAss(hikari::test::withoutKaraokeMarks(session.document())));
            if (update) {
                QFile out(golden);
                ASSERT_TRUE(out.open(QIODevice::WriteOnly));
                const std::string &bytes = departure ? builtIn : upstream;
                out.write(bytes.data(), static_cast<qint64>(bytes.size()));
            }
            EXPECT_EQ(builtIn, textOf(readBytes(golden)));
            if (departure)
                EXPECT_NE(upstream, builtIn) << "upstream karaOK no longer differs; drop the departure";
            else
                EXPECT_EQ(upstream, builtIn) << "upstream karaOK with upstream ln.kara";
            EXPECT_FALSE(generatedLines(builtIn).empty());
        }
}

KaraokePreset translatedToKaraOK(KaraokePreset preset)
{
    for (auto &l : preset.lines) {
        const std::string effect = hikari::application::karaoke_templates::karaOKEffect(narrow(l.effect));
        l.effect.assign(effect.begin(), effect.end());
    }
    return preset;
}

TEST_F(KaraokePresets, StockPresetsTranslatedToKaraOKGiveUpstreamKaraOKsLines)
{
    for (const auto &[file, preset] : presets(false)) {
        SCOPED_TRACE(file.toStdString());
        const auto input = bytesOf(inKaraOKMode(textOf(fixtureWith(translatedToKaraOK(preset)))));
        const std::string upstream = templated(input, upstreamKaraOK());
        ASSERT_FALSE(upstream.empty());
        hikari::application::EditSession session(hikari::core::loadAss(input).document);
        ASSERT_TRUE(apply(session, bundledScript(), kAll));
        EXPECT_EQ(report.value(QStringLiteral("problems")).toInt(-1), 0) << log.join(QString()).toStdString();
        EXPECT_EQ(textOf(hikari::core::encodeAss(hikari::test::withoutKaraokeMarks(session.document()))), upstream);
        EXPECT_FALSE(generatedLines(upstream).empty());
    }
}

TEST_F(KaraokePresets, RegeneratingOneLineChangesNothing)
{
    for (const auto &[file, preset] : presets()) {
        SCOPED_TRACE(file.toStdString());
        hikari::application::EditSession session(hikari::core::loadAss(fixtureWith(preset, fixtureFor(preset))).document);
        ASSERT_TRUE(apply(session, bundledScript(), kAll));
        const std::string whole = textOf(hikari::core::encodeAss(hikari::test::withoutKaraokeMarks(session.document())));
        std::vector<hikari::core::LineId> karaoke;
        for (const auto *l : session.document().lines())
            if (l->effect == u8"karaoke" && l->style == u8"Romaji")
                karaoke.push_back(l->id);
        ASSERT_EQ(karaoke.size(), preset.karaOK ? 4u : 3u);
        for (const auto id : karaoke) {
            session.setSelection(hikari::application::Selection{id, {id}});
            ASSERT_TRUE(apply(session, bundledScript(), kSelected));
            EXPECT_EQ(report.value(QStringLiteral("problems")).toInt(-1), 0);
            EXPECT_EQ(textOf(hikari::core::encodeAss(hikari::test::withoutKaraokeMarks(session.document()))), whole);
        }
    }
}

TEST_F(KaraokePresets, Part6c1ExportsGiveTheEngineLines)
{
    const std::string extraKaraoke =
        R"(Dialogue: 0,0:00:13.00,0:00:16.00,Romaji,,0,0,0,,{\k40}夜|よ{\k40}空|ぞら{\k30}に{\k0} {\k50}星|ほし{\k40}を)"
        "\n"
        R"(Dialogue: 0,0:00:17.00,0:00:19.00,Romaji,,0,0,0,,{\k33}ha{\k17}#{\k29}na)"
        "\n";

    const auto checkGraph = [&](const std::string &label, const std::string &graphJson) {
        SCOPED_TRACE(label);
        const auto graph = hikari::application::parseGraph(graphJson);
        ASSERT_TRUE(graph.has_value()) << label;

        for (const bool karaOK : {false, true}) {
            SCOPED_TRACE(karaOK ? "karaOK" : "stock");
            const auto format = karaOK ? hikari::application::TemplateFormat::KaraOK
                                       : hikari::application::TemplateFormat::Stock;
            const auto exported = hikari::application::exportTemplateLines(*graph, u8"p6c1", format);
            ASSERT_TRUE(exported.has_value())
                << (exported ? "" : exported.error().front().node + ": " + exported.error().front().message);

            const QString baseFixture = karaOK ? QStringLiteral("fixture-karaok.ass") : QStringLiteral("fixture.ass");
            const auto extraFor = [&](const std::string &base) {
                return karaOK ? base + R"(Dialogue: 0,0:00:17.00,0:00:19.00,Romaji,,0,0,0,,{\k33}ha{\k17}#{\k29}na)" "\n"
                              : base + extraKaraoke;
            };

            KaraokePreset graphLine;
            const std::string json = hikari::application::graphText(*graph);
            graphLine.lines.push_back({0, u8"graph p6c1", std::u8string(json.begin(), json.end())});
            const std::string docText = extraFor(textOf(fixtureWith(graphLine, baseFixture)));
            const auto doc = hikari::core::loadAss(bytesOf(docText)).document;
            FakeMeasure measure;
            hikari::application::NodeEffectOptions options;
            options.measure = &measure;
            const auto run =
                hikari::application::runDocumentGraph(doc, hikari::application::documentGraphs(doc).front().line, options);
            ASSERT_TRUE(run.has_value());
            std::vector<std::string> engineLines;
            for (const auto &line : run->lines) {
                std::string text = narrow(hikari::core::legacy::assLineText(line));
                const auto pos = text.find(",fx p6c1,");
                ASSERT_NE(pos, std::string::npos) << text;
                text.replace(pos, 9, ",fx,");
                engineLines.push_back(std::move(text));
            }
            ASSERT_FALSE(engineLines.empty());

            KaraokePreset round;
            for (const auto &l : *exported)
                round.lines.push_back({l.layer, l.effect, l.text});
            const std::string expInput = extraFor(textOf(fixtureWith(round, baseFixture)));
            if (!karaOK)
                EXPECT_EQ(generatedLines(templated(bytesOf(expInput), pristineScript())), engineLines)
                    << "pristine 3.2.2";
            EXPECT_EQ(generatedLines(templated(bytesOf(expInput), bundledScript())), engineLines) << "built-in";
        }
    };

    checkGraph("random-scopes-syl-repeat", R"({"format": 1, "seed": 42, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "rep", "type": "units.repeat", "fields": {"count": 3}},
        {"id": "rg", "type": "math.random", "fields": {"min": 10, "max": 90, "step": 5, "scope": "graph", "seed": 3}},
        {"id": "rl", "type": "math.random", "fields": {"min": -30, "max": 30, "step": 1, "scope": "line", "seed": -7}},
        {"id": "ru", "type": "math.random", "fields": {"min": 80, "max": 120, "step": 0, "scope": "unit", "seed": 19}},
        {"id": "re", "type": "math.random", "fields": {"min": 0, "max": 255, "step": 1, "scope": "element", "seed": 101}},
        {"id": "many", "type": "tags.tags", "fields": {"tags": [
            {"tag": "fs", "value": 40, "input": true},
            {"tag": "frz", "value": 0, "input": true},
            {"tag": "fscx", "value": 100, "input": true},
            {"tag": "alpha", "value": 0, "input": true}]}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "rep.units"}, {"from": "rep.units", "to": "emit.units"},
        {"from": "rg.value", "to": "many.fs"}, {"from": "rl.value", "to": "many.frz"},
        {"from": "ru.value", "to": "many.fscx"}, {"from": "re.value", "to": "many.alpha"},
        {"from": "many.tags", "to": "emit.tags"}]})");

    checkGraph("random-char-line", R"({"format": 1, "seed": 1234567, "nodes": [
        {"id": "ch", "type": "units.for_each", "fields": {"unit": "char", "skip_blank": true}},
        {"id": "rch", "type": "math.random", "fields": {"min": -45, "max": 45, "step": 1, "scope": "element", "seed": 5}},
        {"id": "tch", "type": "tags.tag", "fields": {"tag": "frz"}},
        {"id": "ech", "type": "output.emit", "fields": {"order": 0}},
        {"id": "ln", "type": "units.for_each", "fields": {"unit": "line", "skip_blank": false}},
        {"id": "rln", "type": "math.random", "fields": {"min": 10, "max": 50, "step": 2, "scope": "line", "seed": -2}},
        {"id": "tln", "type": "tags.tag", "fields": {"tag": "bord"}},
        {"id": "eln", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "ch.units", "to": "ech.units"}, {"from": "rch.value", "to": "tch.value"}, {"from": "tch.tags", "to": "ech.tags"},
        {"from": "ln.units", "to": "eln.units"}, {"from": "rln.value", "to": "tln.value"}, {"from": "tln.tags", "to": "eln.tags"}]})");

    checkGraph("random-furi", R"({"format": 1, "seed": 1234567, "nodes": [
        {"id": "fu", "type": "units.for_each", "fields": {"unit": "furi", "skip_blank": true}},
        {"id": "rfu", "type": "math.random", "fields": {"min": 1, "max": 8, "step": 1, "scope": "element", "seed": 9}},
        {"id": "tfu", "type": "tags.tag", "fields": {"tag": "blur"}},
        {"id": "efu", "type": "output.emit", "fields": {"order": 0}}],
      "wires": [
        {"from": "fu.units", "to": "efu.units"}, {"from": "rfu.value", "to": "tfu.value"}, {"from": "tfu.tags", "to": "efu.tags"}]})");

    checkGraph("random-syl-highlights", R"({"format": 1, "seed": 1234567, "nodes": [
        {"id": "ms", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "hl", "type": "units.highlights", "fields": {"skip_blank": true}},
        {"id": "rhl", "type": "math.random", "fields": {"min": 1, "max": 20, "step": 1, "scope": "element", "seed": 13}},
        {"id": "thl", "type": "tags.tag", "fields": {"tag": "shad"}},
        {"id": "ehl", "type": "output.emit", "fields": {"order": 0}}],
      "wires": [
        {"from": "ms.units", "to": "hl.units"}, {"from": "hl.units", "to": "ehl.units"},
        {"from": "rhl.value", "to": "thl.value"}, {"from": "thl.tags", "to": "ehl.tags"}]})");

    checkGraph("particles-rect-ellipse-and-nested-random", R"({"format": 1, "seed": 77, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "info", "type": "units.info"},
        {"id": "rect", "type": "units.particles", "fields": {"count": 3, "area": "rectangle", "scope": "element", "seed": 7}},
        {"id": "rn", "type": "math.random", "fields": {"min": 1, "max": 10, "step": 1, "scope": "element", "seed": 2}},
        {"id": "trect", "type": "tags.tags", "fields": {"tags": [
            {"tag": "pos", "value": [0, 0], "input": true},
            {"tag": "org", "value": [0, 0], "input": true},
            {"tag": "blur", "value": 0, "input": true},
            {"tag": "fscx", "value": 100, "input": true},
            {"tag": "bord", "value": 0, "input": true},
            {"tag": "shad", "value": 0, "input": true}]}},
        {"id": "scale", "type": "math.calculate", "fields": {"op": "lerp", "a": 50, "b": 150}},
        {"id": "erect", "type": "output.emit", "fields": {"order": 0}},
        {"id": "ell", "type": "units.particles", "fields": {"count": 3, "area": "ellipse", "width": 80, "height": 40, "scope": "unit", "seed": -3}},
        {"id": "tell", "type": "tags.tags", "fields": {"tags": [
            {"tag": "pos", "value": [0, 0], "input": true},
            {"tag": "frz", "value": 0, "input": true}]}},
        {"id": "ang", "type": "math.calculate", "fields": {"op": "multiply", "b": 360}},
        {"id": "eell", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "syl.units", "to": "rect.units"},
        {"from": "info.width", "to": "rect.width"}, {"from": "info.height", "to": "rect.height"},
        {"from": "rect.units", "to": "erect.units"},
        {"from": "rect.position", "to": "trect.pos"}, {"from": "rect.offset", "to": "trect.org"},
        {"from": "rn.value", "to": "trect.blur"},
        {"from": "rect.random", "to": "scale.c"}, {"from": "scale.result", "to": "trect.fscx"},
        {"from": "rect.index", "to": "trect.bord"}, {"from": "rect.count", "to": "trect.shad"},
        {"from": "trect.tags", "to": "erect.tags"},
        {"from": "syl.units", "to": "ell.units"}, {"from": "ell.units", "to": "eell.units"},
        {"from": "ell.position", "to": "tell.pos"},
        {"from": "ell.random", "to": "ang.a"}, {"from": "ang.result", "to": "tell.frz"},
        {"from": "tell.tags", "to": "eell.tags"}]})");

    checkGraph("particles-scopes-and-units", R"({"format": 1, "seed": 999, "nodes": [
        {"id": "ch", "type": "units.for_each", "fields": {"unit": "char", "skip_blank": true}},
        {"id": "pc", "type": "units.particles", "fields": {"count": 2, "area": "ellipse", "width": 40, "height": 20, "scope": "graph", "seed": 4}},
        {"id": "tc", "type": "tags.tag", "fields": {"tag": "pos"}},
        {"id": "ec", "type": "output.emit", "fields": {"order": 0}},
        {"id": "ln", "type": "units.for_each", "fields": {"unit": "line", "skip_blank": false}},
        {"id": "pl", "type": "units.particles", "fields": {"count": 2, "area": "rectangle", "width": 200, "height": 50, "scope": "line", "seed": -8}},
        {"id": "tl", "type": "tags.tag", "fields": {"tag": "pos"}},
        {"id": "el", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "ch.units", "to": "pc.units"}, {"from": "pc.units", "to": "ec.units"},
        {"from": "pc.position", "to": "tc.point"}, {"from": "tc.tags", "to": "ec.tags"},
        {"from": "ln.units", "to": "pl.units"}, {"from": "pl.units", "to": "el.units"},
        {"from": "pl.position", "to": "tl.point"}, {"from": "tl.tags", "to": "el.tags"}]})");

    checkGraph("math-all-18-new-ops", R"({"format": 1, "seed": 0, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "info", "type": "units.info"},
        {"id": "p0", "type": "values.point", "fields": {"x": 100, "y": 200}},
        {"id": "phase", "type": "math.calculate", "fields": {"op": "divide", "b": 5}},
        {"id": "neg", "type": "math.calculate", "fields": {"op": "subtract", "b": 4}},
        {"id": "op_clamp", "type": "math.calculate", "fields": {"op": "clamp", "b": 2, "c": 5}},
        {"id": "op_lerp", "type": "math.calculate", "fields": {"op": "lerp", "a": 10, "b": 50}},
        {"id": "op_map", "type": "math.calculate", "fields": {"op": "map_range", "b": 1, "c": 8, "d": -20, "e": 20}},
        {"id": "op_snap", "type": "math.calculate", "fields": {"op": "snap", "b": 15}},
        {"id": "op_sign", "type": "math.calculate", "fields": {"op": "sign"}},
        {"id": "op_frac", "type": "math.calculate", "fields": {"op": "fraction"}},
        {"id": "op_sqrt", "type": "math.calculate", "fields": {"op": "square_root"}},
        {"id": "op_sqrt_neg", "type": "math.calculate", "fields": {"op": "square_root"}},
        {"id": "op_log", "type": "math.calculate", "fields": {"op": "log"}},
        {"id": "op_log_neg", "type": "math.calculate", "fields": {"op": "log"}},
        {"id": "op_exp", "type": "math.calculate", "fields": {"op": "exp"}},
        {"id": "op_tan", "type": "math.calculate", "fields": {"op": "tangent"}},
        {"id": "op_atan2", "type": "math.calculate", "fields": {"op": "atan2", "b": 3}},
        {"id": "op_dist", "type": "math.calculate", "fields": {"op": "distance"}},
        {"id": "op_ang", "type": "math.calculate", "fields": {"op": "angle"}},
        {"id": "op_wsine", "type": "math.calculate", "fields": {"op": "wave_sine", "b": 0, "c": 100}},
        {"id": "op_wtri", "type": "math.calculate", "fields": {"op": "wave_triangle", "b": -10, "c": 10}},
        {"id": "op_wsq", "type": "math.calculate", "fields": {"op": "wave_square", "b": 1, "c": 9}},
        {"id": "op_wsaw", "type": "math.calculate", "fields": {"op": "wave_saw", "b": 0, "c": 50}},
        {"id": "op_ease", "type": "math.calculate", "fields": {"op": "ease", "ease": "in_out"}},
        {"id": "many", "type": "tags.tags", "fields": {"tags": [
            {"tag": "blur", "value": 0, "input": true},
            {"tag": "fs", "value": 0, "input": true},
            {"tag": "frz", "value": 0, "input": true},
            {"tag": "fscx", "value": 0, "input": true},
            {"tag": "fscy", "value": 0, "input": true},
            {"tag": "fsp", "value": 0, "input": true},
            {"tag": "bord", "value": 0, "input": true},
            {"tag": "xbord", "value": 0, "input": true},
            {"tag": "ybord", "value": 0, "input": true},
            {"tag": "shad", "value": 0, "input": true},
            {"tag": "xshad", "value": 0, "input": true},
            {"tag": "yshad", "value": 0, "input": true},
            {"tag": "frx", "value": 0, "input": true},
            {"tag": "fry", "value": 0, "input": true},
            {"tag": "fax", "value": 0, "input": true},
            {"tag": "fay", "value": 0, "input": true},
            {"tag": "pbo", "value": 0, "input": true},
            {"tag": "be", "value": 0, "input": true},
            {"tag": "k", "value": 0, "input": true},
            {"tag": "kf", "value": 0, "input": true}]}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"},
        {"from": "info.i", "to": "phase.a"}, {"from": "info.i", "to": "neg.a"},
        {"from": "info.i", "to": "op_clamp.a"}, {"from": "phase.result", "to": "op_lerp.c"},
        {"from": "info.i", "to": "op_map.a"}, {"from": "info.width", "to": "op_snap.a"},
        {"from": "neg.result", "to": "op_sign.a"}, {"from": "phase.result", "to": "op_frac.a"},
        {"from": "info.width", "to": "op_sqrt.a"}, {"from": "neg.result", "to": "op_sqrt_neg.a"},
        {"from": "info.i", "to": "op_log.a"}, {"from": "neg.result", "to": "op_log_neg.a"},
        {"from": "phase.result", "to": "op_exp.a"}, {"from": "info.i", "to": "op_tan.a"},
        {"from": "neg.result", "to": "op_atan2.a"},
        {"from": "p0.point", "to": "op_dist.p"}, {"from": "info.position", "to": "op_dist.q"},
        {"from": "p0.point", "to": "op_ang.p"}, {"from": "info.position", "to": "op_ang.q"},
        {"from": "phase.result", "to": "op_wsine.a"}, {"from": "phase.result", "to": "op_wtri.a"},
        {"from": "phase.result", "to": "op_wsq.a"}, {"from": "phase.result", "to": "op_wsaw.a"},
        {"from": "phase.result", "to": "op_ease.a"},
        {"from": "op_clamp.result", "to": "many.blur"}, {"from": "op_lerp.result", "to": "many.fs"},
        {"from": "op_map.result", "to": "many.frz"}, {"from": "op_snap.result", "to": "many.fscx"},
        {"from": "op_sign.result", "to": "many.fscy"}, {"from": "op_frac.result", "to": "many.fsp"},
        {"from": "op_sqrt.result", "to": "many.bord"}, {"from": "op_sqrt_neg.result", "to": "many.xbord"},
        {"from": "op_log.result", "to": "many.ybord"}, {"from": "op_log_neg.result", "to": "many.shad"},
        {"from": "op_exp.result", "to": "many.xshad"}, {"from": "op_tan.result", "to": "many.yshad"},
        {"from": "op_atan2.result", "to": "many.frx"}, {"from": "op_dist.result", "to": "many.fry"},
        {"from": "op_ang.result", "to": "many.fax"}, {"from": "op_wsine.result", "to": "many.fay"},
        {"from": "op_wtri.result", "to": "many.pbo"}, {"from": "op_wsq.result", "to": "many.be"},
        {"from": "op_wsaw.result", "to": "many.k"}, {"from": "op_ease.result", "to": "many.kf"},
        {"from": "many.tags", "to": "emit.tags"}]})");

    checkGraph("new-tags-several-tags-rect-clips-retime", R"({"format": 1, "seed": 5, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "info", "type": "units.info"},
        {"id": "ret", "type": "time.retime", "fields": {"mode": "syl", "start_offset": 19.9, "end_offset": -14.9}},
        {"id": "rect", "type": "drawings.shape", "fields": {"shape": "m 0 0 l 200 0 200 100 0 100", "scale": 2}},
        {"id": "t_fade", "type": "tags.tag", "fields": {"tag": "fade", "fade": [255, 0, 255, 0, 120, 240, 360]}},
        {"id": "t_clip", "type": "tags.tag", "fields": {"tag": "clip", "drawing": "m 10 20 l 90 20 90 60 10 60"}},
        {"id": "t_iclip", "type": "tags.tag", "fields": {"tag": "iclip"}},
        {"id": "many", "type": "tags.tags", "fields": {"tags": [
            {"tag": "kt", "value": 15, "input": false},
            {"tag": "fe", "value": 1, "input": false},
            {"tag": "pbo", "value": -4, "input": false},
            {"tag": "a", "value": 2, "input": false},
            {"tag": "fr", "value": 0, "input": true},
            {"tag": "c", "value": "#3366FF", "input": false},
            {"tag": "fn", "value": "Arial", "input": false},
            {"tag": "clip", "value": "m 5 6 l 75 6 75 46 5 46", "input": false},
            {"tag": "pos", "value": [0, 0], "input": true}]}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"},
        {"from": "ret.start", "to": "emit.start"}, {"from": "ret.end", "to": "emit.end"},
        {"from": "t_fade.tags", "to": "t_clip.before"},
        {"from": "t_clip.tags", "to": "t_iclip.before"},
        {"from": "rect.drawing", "to": "t_iclip.drawing"},
        {"from": "t_iclip.tags", "to": "many.before"},
        {"from": "info.i", "to": "many.fr"}, {"from": "info.position", "to": "many.pos"},
        {"from": "many.tags", "to": "emit.tags"}]})");

    const auto presets = hikari::application::nodeGraphPresets();
    const auto burst =
        std::ranges::find(presets, std::string_view("particle-burst"), &hikari::application::NodeGraphPreset::example);
    ASSERT_NE(burst, presets.end());
    checkGraph("particle-burst", std::string(burst->graph));
}

TEST_F(KaraokePresets, BuildExportsGiveTheEngineLines)
{
    const std::string extraKaraoke =
        R"(Dialogue: 0,0:00:13.00,0:00:16.00,Romaji,,0,0,0,,{\k40}夜|よ{\k40}空|ぞら{\k30}に{\k0} {\k50}星|ほし{\k40}を)"
        "\n"
        R"(Dialogue: 0,0:00:17.00,0:00:19.00,Romaji,,0,0,0,,{\k33}ha{\k17}#{\k29}na)"
        "\n";

    hikari::backends::LuaNodeHelper luaHelper({.helper = QStringLiteral(HIKARI_LUA_HELPER)});

    const auto checkGraph = [&](const std::string &label, const std::string &graphJson, bool trustLua = false) {
        SCOPED_TRACE(label);
        const auto graph = hikari::application::parseGraph(graphJson);
        ASSERT_TRUE(graph.has_value()) << label;

        for (const bool karaOK : {false, true}) {
            SCOPED_TRACE(karaOK ? "karaOK" : "stock");
            const auto format = karaOK ? hikari::application::TemplateFormat::KaraOK
                                       : hikari::application::TemplateFormat::Stock;
            const auto exported = hikari::application::exportTemplateLines(*graph, u8"p6c2", format, trustLua);
            ASSERT_TRUE(exported.has_value())
                << (exported ? "" : exported.error().front().node + ": " + exported.error().front().message);

            const QString baseFixture = karaOK ? QStringLiteral("fixture-karaok.ass") : QStringLiteral("fixture.ass");
            const auto extraFor = [&](const std::string &base) {
                return karaOK ? base + R"(Dialogue: 0,0:00:17.00,0:00:19.00,Romaji,,0,0,0,,{\k33}ha{\k17}#{\k29}na)" "\n"
                              : base + extraKaraoke;
            };

            KaraokePreset graphLine;
            const std::string json = hikari::application::graphText(*graph);
            graphLine.lines.push_back({0, u8"graph p6c2", std::u8string(json.begin(), json.end())});
            const std::string docText = extraFor(textOf(fixtureWith(graphLine, baseFixture)));
            const auto doc = hikari::core::loadAss(bytesOf(docText)).document;
            FakeMeasure measure;
            hikari::application::NodeEffectOptions options;
            options.measure = &measure;
            options.trustLua = trustLua;
            options.lua = trustLua ? &luaHelper : nullptr;
            const auto run =
                hikari::application::runDocumentGraph(doc, hikari::application::documentGraphs(doc).front().line, options);
            ASSERT_TRUE(run.has_value());
            ASSERT_TRUE(run->problems.empty())
                << (run->problems.empty() ? "" : run->problems.front().node + ": " + run->problems.front().message);
            std::vector<std::string> engineLines;
            for (const auto &line : run->lines) {
                std::string text = narrow(hikari::core::legacy::assLineText(line));
                const auto pos = text.find(",fx p6c2,");
                ASSERT_NE(pos, std::string::npos) << text;
                text.replace(pos, 9, ",fx,");
                engineLines.push_back(std::move(text));
            }
            ASSERT_FALSE(engineLines.empty());

            KaraokePreset round;
            for (const auto &l : *exported)
                round.lines.push_back({l.layer, l.effect, l.text});
            const std::string expInput = extraFor(textOf(fixtureWith(round, baseFixture)));
            if (!karaOK)
                EXPECT_EQ(generatedLines(templated(bytesOf(expInput), pristineScript())), engineLines)
                    << "pristine 3.2.2";
            EXPECT_EQ(generatedLines(templated(bytesOf(expInput), bundledScript())), engineLines) << "built-in";
        }
    };

    checkGraph("build-per-line-and-per-unit-text-drawing", R"json({"format": 1, "seed": 11, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "c1", "type": "tags.tag", "fields": {"tag": "1c", "colour": "#FF5522"}},
        {"id": "tr", "type": "tags.transform"},
        {"id": "bline", "type": "output.build", "fields": {"per": "line"}},
        {"id": "el", "type": "output.emit", "fields": {"order": 0}},
        {"id": "rep", "type": "units.repeat", "fields": {"count": 2}},
        {"id": "sh", "type": "drawings.shape", "fields": {"shape": "m 0 0 l 12 0 12 12 0 12", "scale": 1}},
        {"id": "c2", "type": "tags.tag", "fields": {"tag": "3c", "colour": "#22AAFF"}},
        {"id": "et", "type": "tags.tag", "fields": {"tag": "an", "value": 5}},
        {"id": "bunit", "type": "output.build", "fields": {"per": "unit"}},
        {"id": "eu", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "syl.units", "to": "bline.units"},
        {"from": "c1.tags", "to": "tr.tags"},
        {"from": "bline.piece_start", "to": "tr.t1"},
        {"from": "bline.piece_end", "to": "tr.t2"},
        {"from": "tr.tags", "to": "bline.tags"},
        {"from": "bline.units", "to": "el.units"},
        {"from": "syl.units", "to": "rep.units"},
        {"from": "rep.units", "to": "bunit.units"},
        {"from": "sh.drawing", "to": "bunit.drawing"},
        {"from": "c2.tags", "to": "bunit.tags"},
        {"from": "et.tags", "to": "eu.tags"},
        {"from": "bunit.units", "to": "eu.units"}]})json");

    checkGraph("build-move-pieces-path-and-timing", R"json({"format": 1, "seed": 17, "nodes": [
        {"id": "ln", "type": "units.for_each", "fields": {"unit": "line", "skip_blank": false}},
        {"id": "rep", "type": "units.repeat", "fields": {"count": 2}},
        {"id": "an", "type": "tags.tag", "fields": {"tag": "an", "value": 7}},
        {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos", "point": [120, 220]}},
        {"id": "col", "type": "tags.tag", "fields": {"tag": "1c", "colour": "#33EE66"}},
        {"id": "a1", "type": "tags.tag", "fields": {"tag": "1a", "alpha": 48}},
        {"id": "mv_len", "type": "tags.move", "fields": {
            "mode": "pieces", "path": "120, 220, 140, 220, 260, 220",
            "timing": "by_length", "timed": true, "t1": 150, "t2": 1150}},
        {"id": "txt", "type": "values.text", "fields": {"value": "AB"}},
        {"id": "b1", "type": "output.build", "fields": {"per": "line"}},
        {"id": "e1", "type": "output.emit", "fields": {"order": 0}},
        {"id": "mv_even", "type": "tags.move", "fields": {
            "mode": "pieces", "path": "0, 0, 20, 0, 120, 40",
            "relative": true, "rotation": 30, "scale": 1.25,
            "timing": "even", "timed": true, "t1": 100, "t2": 900}},
        {"id": "sh", "type": "drawings.shape", "fields": {"shape": "m 4 8 l 24 8 24 28 4 28", "scale": 1}},
        {"id": "b2", "type": "output.build", "fields": {"per": "line"}},
        {"id": "e2", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "ln.units", "to": "rep.units"},
        {"from": "rep.units", "to": "b1.units"},
        {"from": "col.tags", "to": "a1.before"},
        {"from": "a1.tags", "to": "mv_len.before"},
        {"from": "mv_len.tags", "to": "b1.tags"},
        {"from": "txt.value", "to": "b1.text"},
        {"from": "an.tags", "to": "pos.before"},
        {"from": "pos.tags", "to": "e1.tags"},
        {"from": "b1.units", "to": "e1.units"},
        {"from": "ln.units", "to": "b2.units"},
        {"from": "mv_even.tags", "to": "b2.tags"},
        {"from": "sh.drawing", "to": "b2.drawing"},
        {"from": "pos.tags", "to": "e2.tags"},
        {"from": "b2.units", "to": "e2.units"}]})json");

    checkGraph("build-move-pieces-lua-path-expression", R"json({"format": 1, "seed": 23, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "an", "type": "tags.tag", "fields": {"tag": "an", "value": 5}},
        {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos", "point": [300, 180]}},
        {"id": "mv", "type": "tags.move", "fields": {
            "mode": "pieces",
            "path_expression": "u.x + t * (u.width + 20) + index * 3, u.y - math.sin(t * math.pi) * (count * 2)",
            "timing": "by_length",
            "timed": true, "t1": 50, "t2": 450}},
        {"id": "build", "type": "output.build", "fields": {"per": "line"}},
        {"id": "emit", "type": "output.emit", "fields": {"order": 0}}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "mv.tags", "to": "build.tags"},
        {"from": "an.tags", "to": "pos.before"},
        {"from": "pos.tags", "to": "emit.tags"},
        {"from": "build.units", "to": "emit.units"}]})json", true);

    checkGraph("build-random-scopes-seed-and-particles", R"json({"format": 1, "seed": 42, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "info", "type": "units.info"},
        {"id": "cnt", "type": "math.calculate", "fields": {"op": "clamp", "b": 1, "c": 3}},
        {"id": "pt", "type": "units.particles", "fields": {"count": 2, "area": "ellipse", "width": 60, "height": 30, "scope": "element", "seed": 5}},
        {"id": "rg", "type": "math.random", "fields": {"min": 10, "max": 80, "step": 2, "scope": "graph", "seed": 3}},
        {"id": "rl", "type": "math.random", "fields": {"min": -20, "max": 20, "step": 1, "scope": "line", "seed": -4}},
        {"id": "ru", "type": "math.random", "fields": {"min": 50, "max": 150, "step": 5, "scope": "unit", "seed": 9}},
        {"id": "re", "type": "math.random", "fields": {"min": 0, "max": 200, "step": 1, "scope": "element", "seed": 17}},
        {"id": "tags", "type": "tags.tags", "fields": {"tags": [
            {"tag": "fs", "value": 40, "input": true},
            {"tag": "frz", "value": 0, "input": true},
            {"tag": "fscx", "value": 100, "input": true},
            {"tag": "alpha", "value": 0, "input": true}]}},
        {"id": "bline", "type": "output.build", "fields": {"per": "line", "scope": "line", "seed": 13}},
        {"id": "el", "type": "output.emit", "fields": {"order": 0}},
        {"id": "bunit", "type": "output.build", "fields": {"per": "unit", "scope": "line", "seed": -7}},
        {"id": "eu", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "syl.units", "to": "pt.units"},
        {"from": "info.i", "to": "cnt.a"},
        {"from": "cnt.result", "to": "pt.count"},
        {"from": "pt.units", "to": "bline.units"},
        {"from": "rg.value", "to": "tags.fs"},
        {"from": "rl.value", "to": "tags.frz"},
        {"from": "ru.value", "to": "tags.fscx"},
        {"from": "re.value", "to": "tags.alpha"},
        {"from": "tags.tags", "to": "bline.tags"},
        {"from": "bline.units", "to": "el.units"},
        {"from": "pt.units", "to": "bunit.units"},
        {"from": "tags.tags", "to": "bunit.tags"},
        {"from": "bunit.units", "to": "eu.units"}]})json");

    checkGraph("build-char-furi-highlights-inline-fx-retime", R"json({"format": 1, "seed": 99, "nodes": [
        {"id": "ch", "type": "units.for_each", "fields": {"unit": "char", "skip_blank": true}},
        {"id": "bc", "type": "output.build", "fields": {"per": "line"}},
        {"id": "ret", "type": "time.retime", "fields": {"mode": "line", "start_offset": -50, "end_offset": 100}},
        {"id": "ec", "type": "output.emit", "fields": {"order": 0}},
        {"id": "fu", "type": "units.for_each", "fields": {"unit": "furi", "skip_blank": true}},
        {"id": "bf", "type": "output.build", "fields": {"per": "line"}},
        {"id": "ef", "type": "output.emit", "fields": {"order": 1}},
        {"id": "sy", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "hl", "type": "units.highlights", "fields": {"skip_blank": true}},
        {"id": "bh", "type": "output.build", "fields": {"per": "line"}},
        {"id": "eh", "type": "output.emit", "fields": {"order": 2}},
        {"id": "fx", "type": "units.inline_fx", "fields": {"fx": "lead"}},
        {"id": "bfx", "type": "output.build", "fields": {"per": "line"}},
        {"id": "cmp", "type": "math.compare", "fields": {"op": "greater", "b": 0}},
        {"id": "info", "type": "units.info"},
        {"id": "efx", "type": "output.emit", "fields": {"order": 3}}],
      "wires": [
        {"from": "ch.units", "to": "bc.units"},
        {"from": "bc.units", "to": "ec.units"},
        {"from": "ret.start", "to": "ec.start"},
        {"from": "ret.end", "to": "ec.end"},
        {"from": "fu.units", "to": "bf.units"},
        {"from": "bf.units", "to": "ef.units"},
        {"from": "sy.units", "to": "hl.units"},
        {"from": "hl.units", "to": "bh.units"},
        {"from": "bh.units", "to": "eh.units"},
        {"from": "sy.units", "to": "fx.units"},
        {"from": "fx.units", "to": "bfx.units"},
        {"from": "info.duration", "to": "cmp.a"},
        {"from": "cmp.result", "to": "efx.when"},
        {"from": "bfx.units", "to": "efx.units"}]})json");

    checkGraph("build-multi-emit-per-unit-untimed-move-and-layer", R"json({"format": 1, "seed": 31, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "an", "type": "tags.tag", "fields": {"tag": "an", "value": 7}},
        {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos", "point": [80, 140]}},
        {"id": "mv", "type": "tags.move", "fields": {
            "mode": "pieces", "path": "80, 140, 180, 140", "timing": "by_length", "timed": false}},
        {"id": "bu0", "type": "output.build", "fields": {"per": "unit"}},
        {"id": "eu0", "type": "output.emit", "fields": {"order": 0, "layer": 0}},
        {"id": "info", "type": "units.info"},
        {"id": "lay", "type": "math.calculate", "fields": {"op": "add", "b": 1}},
        {"id": "c1", "type": "tags.tag", "fields": {"tag": "1c", "colour": "#FFEE33"}},
        {"id": "bu1", "type": "output.build", "fields": {"per": "unit"}},
        {"id": "eu1", "type": "output.emit", "fields": {"order": 1}},
        {"id": "bl", "type": "output.build", "fields": {"per": "line"}},
        {"id": "el", "type": "output.emit", "fields": {"order": 2, "layer": 3}}],
      "wires": [
        {"from": "syl.units", "to": "bu0.units"},
        {"from": "mv.tags", "to": "bu0.tags"},
        {"from": "an.tags", "to": "pos.before"},
        {"from": "pos.tags", "to": "eu0.tags"},
        {"from": "bu0.units", "to": "eu0.units"},
        {"from": "syl.units", "to": "bu1.units"},
        {"from": "c1.tags", "to": "bu1.tags"},
        {"from": "info.i", "to": "lay.a"},
        {"from": "lay.result", "to": "eu1.layer"},
        {"from": "bu1.units", "to": "eu1.units"},
        {"from": "syl.units", "to": "bl.units"},
        {"from": "bl.units", "to": "el.units"}]})json");
}

}
