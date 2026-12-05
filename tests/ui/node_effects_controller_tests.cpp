#include "code_spans.h"
#include "node_catalogue_text.h"
#include "node_effects_controller.h"
#include "template_editor_controller.h"

#include "hikari/application/edit_session.h"
#include "hikari/application/node_catalogue.h"
#include "hikari/application/node_graph.h"
#include "hikari/application/node_graph_editing.h"
#include "hikari/application/plugin_content.h"
#include "hikari/application/script_resolution.h"
#include "hikari/application/typesetting_graphs.h"
#include "hikari/core/ass_load.h"
#include "hikari/core/ass_save.h"

#include <QClipboard>
#include <QFile>
#include <QGuiApplication>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QTranslator>
#include <QtTest>

#include <algorithm>
#include <cstring>
#include <optional>

using namespace hikari;
using ui::NodeEffectsController;
using ui::TemplateEditorController;

namespace {

core::Document fixture()
{
    QFile f(QStringLiteral(HIKARI_KARAOKE_PRESET_FIXTURES "/fixture.ass"));
    if (!f.open(QIODevice::ReadOnly))
        return {};
    const QByteArray data = f.readAll();
    std::vector<std::byte> bytes(static_cast<std::size_t>(data.size()));
    std::memcpy(bytes.data(), data.constData(), bytes.size());
    return core::loadAss(bytes).document;
}

int presetIndex(const QString &file)
{
    const auto all = application::nodeGraphPresets();
    for (std::size_t i = 0; i < all.size(); ++i)
        if (QString::fromUtf8(all[i].templateFile.data(), qsizetype(all[i].templateFile.size())) == file)
            return int(i);
    return -1;
}

std::vector<std::string> historyNames(const application::EditSession &s)
{
    std::vector<std::string> out;
    for (const auto &step : s.history())
        out.push_back(step.name);
    return out;
}

class FortyTwo : public application::LuaNodePort {
public:
    std::expected<std::vector<std::vector<application::NodeValue>>, Failure> run(const Call &call) override
    {
        ++calls;
        return std::vector<std::vector<application::NodeValue>>(call.rows.size(), {42.0});
    }
    int calls = 0;
};

QVariantMap nodeNamed(const NodeEffectsController &c, const QString &id)
{
    for (const QVariant &n : c.nodes())
        if (n.toMap().value(QStringLiteral("id")).toString() == id)
            return n.toMap();
    return {};
}

bool hasWire(const NodeEffectsController &c, const QString &from, const QString &fromPort, const QString &to,
             const QString &toPort)
{
    return std::ranges::any_of(c.wires(), [&](const QVariant &w) {
        const auto m = w.toMap();
        return m.value(QStringLiteral("fromNode")).toString() == from && m.value(QStringLiteral("fromPort")).toString() == fromPort
               && m.value(QStringLiteral("toNode")).toString() == to && m.value(QStringLiteral("toPort")).toString() == toPort;
    });
}

QVariantMap inputNamed(const QVariantMap &node, const QString &name)
{
    for (const QVariant &p : node.value(QStringLiteral("inputs")).toList())
        if (p.toMap().value(QStringLiteral("name")).toString() == name)
            return p.toMap();
    return {};
}

std::vector<std::string> linesText(const application::EditSession &s)
{
    std::vector<std::string> out;
    for (const core::LineRecord *l : s.document().lines()) {
        const std::u8string text = core::legacy::assLineText(*l);
        out.emplace_back(text.begin(), text.end());
    }
    return out;
}

std::vector<core::LineId> lineIds(const application::EditSession &s)
{
    std::vector<core::LineId> out;
    for (const core::LineRecord *l : s.document().lines())
        out.push_back(l->id);
    return out;
}

const core::LineRecord *lineOf(const core::Document &doc, core::LineId id)
{
    for (const core::LineRecord *l : doc.lines())
        if (l->id == id)
            return l;
    return nullptr;
}

bool setLineText(application::EditSession &s, core::LineId id, std::u8string text)
{
    application::Command command;
    command.name = "Edit Line";
    command.expectedRevision = s.revision();
    command.apply = [&](core::Document &d) {
        return d.editLine(id, [&](core::LineRecord &l) { l.text = text; });
    };
    return s.run(command).has_value();
}

int shakeIndex()
{
    const auto all = application::typesettingGraphs();
    for (std::size_t i = 0; i < all.size(); ++i)
        if (all[i].id == "shake")
            return int(i);
    return -1;
}

}

class NodeEffectsControllerTests : public QObject {
    Q_OBJECT

    std::optional<application::EditSession> m_session;
    std::unique_ptr<NodeEffectsController> m_controller;

    NodeEffectsController &controller() { return *m_controller; }
    void waitForApply() { QTRY_VERIFY(controller().applying().isEmpty()); }

private slots:
    void init()
    {
        m_session.emplace(fixture());
        m_controller = std::make_unique<NodeEffectsController>();
        m_controller->setSessionSource([this] { return &*m_session; });
        m_controller->setEditable(true);
        m_controller->setDelays(0, 60000);
        m_controller->setShown(true);
    }

    void everyCatalogueNodeHasTranslatableText()
    {
        const auto missing = ui::untranslatedCatalogueText(application::nodeCatalogue());
        QVERIFY2(missing.empty(), missing.empty() ? "" : missing.front().c_str());
    }

    void everyCatalogueTextShowsItsCodeSpansWithoutBackticks()
    {
        int spans = 0;
        for (const QString language : {QString(), QStringLiteral("ko_KR"), QStringLiteral("pl"), QStringLiteral("ta"),
                                       QStringLiteral("th_TH")}) {
            QTranslator translator;
            if (!language.isEmpty()) {
                QVERIFY(translator.load(QStringLiteral(HIKARI_QM_DIR "/hikarisub_%1.qm").arg(language)));
                QCoreApplication::installTranslator(&translator);
            }
            auto remove = qScopeGuard([&] { QCoreApplication::removeTranslator(&translator); });
            for (const application::NodeSpec &node : application::nodeCatalogue()) {
                QStringList texts{ui::nodeSummary(node.id)};
                for (const application::FieldSpec &field : node.fields)
                    texts << ui::nodeFieldSummary(node.id, field.name);
                for (const QString &text : texts) {
                    const QString where = language + QStringLiteral(" ") + QString::fromStdString(node.id) + QStringLiteral(": ") + text;
                    const auto marks = text.count(u'`');
                    QVERIFY2(marks % 2 == 0, qPrintable(where));
                    const QString rich = ui::codeSpansRichText(text, Qt::gray);
                    QVERIFY2(!rich.contains(u'`'), qPrintable(where));
                    QCOMPARE(rich.count(QStringLiteral("background-color")), marks / 2);
                    QCOMPARE(rich.count(QStringLiteral("<span")), rich.count(QStringLiteral("</span>")));
                    QVERIFY2(!ui::withoutCodeMarks(text).contains(u'`'), qPrintable(where));
                    spans += int(marks / 2);
                }
            }
        }
        QVERIFY(spans > 0);
        QCOMPARE(ui::codeSpansRichText(QStringLiteral("\\t over `tags` <after> `before`"), QColor(0x223344)),
                 QStringLiteral("\\t over <span style=\"background-color:#223344;\">&#8239;<span style=\"font-family:monospace;\">tags</span>&#8239;</span>"
                                " &lt;after&gt; <span style=\"background-color:#223344;\">&#8239;<span style=\"font-family:monospace;\">before</span>&#8239;</span>"));
        QCOMPARE(ui::withoutCodeMarks(QStringLiteral("\\t over `tags`")), QStringLiteral("\\t over tags"));
    }

    void aFileWithoutGraphsOffersPresets()
    {
        QVERIFY(!controller().hasGraph());
        QCOMPARE(controller().graphs().size(), 0);
        QCOMPARE(controller().presets().size(), qsizetype(application::nodeGraphPresets().size()));
        for (const QVariant &p : controller().presets())
            QVERIFY(!p.toMap().value(QStringLiteral("title")).toString().isEmpty());
    }

    void aPresetIsOneUndoStepAndItsLinesPreview()
    {
        const std::size_t before = m_session->historySize();
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("10-palette.ass"))));
        QCOMPARE(m_session->historySize(), before + 1);
        QCOMPARE(historyNames(*m_session).back(), std::string("New graph"));
        QVERIFY(controller().hasGraph());
        QCOMPARE(controller().style(), QStringLiteral("Romaji"));
        QCOMPARE(controller().sources().size(), 3);
        QVERIFY(controller().problems().isEmpty());
        QTRY_VERIFY(!controller().previewLines().isEmpty());
        QVERIFY(controller().canApply());
    }

    void canvasEditsMergeIntoOneEditGraphStep()
    {
        QVERIFY(controller().newGraph());
        const std::size_t before = m_session->historySize();
        const QString random = controller().addNode(QStringLiteral("math.random"), 400, 40);
        QCOMPARE(random, QStringLiteral("random"));
        controller().moveNode(random, 420, 60);
        controller().setField(random, QStringLiteral("max"), 5);
        QCOMPARE(m_session->historySize(), before);
        controller().commit();
        QCOMPARE(m_session->historySize(), before + 1);
        QCOMPARE(historyNames(*m_session).back(), std::string("Edit graph"));
        QCOMPARE(nodeNamed(controller(), random).value(QStringLiteral("x")).toDouble(), 420.0);
        QVERIFY(m_session->undo());
        controller().refresh();
        QVERIFY(nodeNamed(controller(), random).isEmpty());
    }

    void refusedWiresSayWhy()
    {
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("10-palette.ass"))));
        QCOMPARE(controller().wireProblem(QStringLiteral("palette"), QStringLiteral("value"), QStringLiteral("place"),
                                          QStringLiteral("b")),
                 QStringLiteral("A Colour can’t connect to a Number input."));
        QCOMPARE(controller().wireProblem(QStringLiteral("fill"), QStringLiteral("tags"), QStringLiteral("fade"),
                                          QStringLiteral("before")),
                 QStringLiteral("That wire would make a loop."));
        const auto wires = controller().wires().size();
        QVERIFY(!controller().connectPorts(QStringLiteral("palette"), QStringLiteral("value"), QStringLiteral("place"),
                                           QStringLiteral("b")).isEmpty());
        QCOMPARE(controller().wires().size(), wires);
    }

    void addNodeFromADroppedWireWiresIt()
    {
        QVERIFY(controller().newGraph());
        QVERIFY(controller().nodeTypesTaking(QStringLiteral("Units")).contains(QStringLiteral("output.emit")));
        QVERIFY(!controller().nodeTypesTaking(QStringLiteral("Units")).contains(QStringLiteral("values.number")));
        const QString info = controller().addNode(QStringLiteral("text.join"), 300, 200, QStringLiteral("syl"),
                                                  QStringLiteral("units"));
        QVERIFY(std::ranges::any_of(controller().wires(), [&](const QVariant &w) {
            const auto m = w.toMap();
            return m.value(QStringLiteral("toNode")).toString() == info && m.value(QStringLiteral("fromNode")).toString() == "syl";
        }));
        QCOMPARE(controller().selection(), QStringList{info});
        QCOMPARE(controller().recent().front().toMap().value(QStringLiteral("type")).toString(), QStringLiteral("text.join"));
    }

    void aNodeInsertedIntoAWireTakesItsPlace()
    {
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("10-palette.ass"))));
        const QString calc = controller().insertNodeOnWire(QStringLiteral("math.calculate"), 100, 100, QStringLiteral("place"),
                                                           QStringLiteral("result"), QStringLiteral("palette"), QStringLiteral("index"));
        QVERIFY(!calc.isEmpty());
        QVERIFY(hasWire(controller(), QStringLiteral("place"), QStringLiteral("result"), calc, QStringLiteral("a")));
        QVERIFY(hasWire(controller(), calc, QStringLiteral("result"), QStringLiteral("palette"), QStringLiteral("index")));
        QVERIFY(!hasWire(controller(), QStringLiteral("place"), QStringLiteral("result"), QStringLiteral("palette"), QStringLiteral("index")));
        QCOMPARE(controller().selection(), QStringList{calc});
        QVERIFY(controller().insertNodeOnWire(QStringLiteral("text.join"), 0, 0, calc, QStringLiteral("result"),
                                              QStringLiteral("palette"), QStringLiteral("index")).isEmpty());
    }

    void connectChoicesAreThePortsThatFit()
    {
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("10-palette.ass"))));
        const QVariantList feeding = controller().connectChoices(QStringLiteral("palette"), QStringLiteral("index"), true);
        QVERIFY(std::ranges::any_of(feeding, [](const QVariant &c) {
            return c.toMap().value(QStringLiteral("node")).toString() == "place" && c.toMap().value(QStringLiteral("port")).toString() == "result";
        }));
        QVERIFY(std::ranges::none_of(feeding, [](const QVariant &c) {
            return c.toMap().value(QStringLiteral("node")).toString() == "palette"
                   || c.toMap().value(QStringLiteral("type")).toString() == "Colour";
        }));
        const QVariantList taking = controller().connectChoices(QStringLiteral("fill"), QStringLiteral("tags"), false);
        QVERIFY(std::ranges::none_of(taking, [](const QVariant &c) { return c.toMap().value(QStringLiteral("node")).toString() == "fade"; }));
    }

    void disconnectAllAndResetLeaveTheNode()
    {
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("10-palette.ass"))));
        controller().disconnectAll(QStringLiteral("fill"));
        QVERIFY(std::ranges::none_of(controller().wires(), [](const QVariant &w) {
            return w.toMap().value(QStringLiteral("fromNode")).toString() == "fill" || w.toMap().value(QStringLiteral("toNode")).toString() == "fill";
        }));
        QVERIFY(!nodeNamed(controller(), QStringLiteral("fill")).isEmpty());

        const QString calc = controller().addNode(QStringLiteral("math.calculate"), 0, 0);
        controller().setField(calc, QStringLiteral("b"), 3);
        QVERIFY(inputNamed(nodeNamed(controller(), calc), QStringLiteral("b")).value(QStringLiteral("changed")).toBool());
        QCOMPARE(inputNamed(nodeNamed(controller(), calc), QStringLiteral("b")).value(QStringLiteral("fallback")).toString(), QStringLiteral("0"));
        controller().resetField(calc, QStringLiteral("b"));
        QVERIFY(!inputNamed(nodeNamed(controller(), calc), QStringLiteral("b")).value(QStringLiteral("changed")).toBool());
    }

    void copyCutPasteAndDuplicateGoThroughTheClipboard()
    {
        QVERIFY(controller().newGraph());
        QGuiApplication::clipboard()->setText(QStringLiteral("not a graph"));
        QVERIFY(!controller().canPaste());
        QVERIFY(controller().paste(0, 0).isEmpty());

        const QString number = controller().addNode(QStringLiteral("values.number"), 100, 200);
        const QString calc = controller().addNode(QStringLiteral("math.calculate"), 400, 200);
        QCOMPARE(controller().connectPorts(number, QStringLiteral("value"), calc, QStringLiteral("a")), QString());
        const QString lone = controller().addNode(QStringLiteral("math.random"), 400, 500);
        controller().setSelection({number, calc});
        QSignalSpy clipboardChanged(&controller(), &NodeEffectsController::clipboardChanged);
        QVERIFY(controller().copySelection());
        QVERIFY(!clipboardChanged.isEmpty());
        QVERIFY(controller().canPaste());

        const QStringList pasted = controller().paste(1000, 2000);
        QCOMPARE(pasted, (QStringList{number + "_2", calc + "_2"}));
        QCOMPARE(controller().selection(), pasted);
        QCOMPARE(nodeNamed(controller(), pasted[0]).value(QStringLiteral("x")).toDouble(), 1000.0);
        QCOMPARE(nodeNamed(controller(), pasted[0]).value(QStringLiteral("y")).toDouble(), 2000.0);
        QCOMPARE(nodeNamed(controller(), pasted[1]).value(QStringLiteral("x")).toDouble(), 1300.0);
        QVERIFY(hasWire(controller(), pasted[0], QStringLiteral("value"), pasted[1], QStringLiteral("a")));

        const QStringList copies = controller().duplicateSelection();
        QCOMPARE(copies, (QStringList{number + "_3", calc + "_3"}));
        QCOMPARE(nodeNamed(controller(), copies[0]).value(QStringLiteral("x")).toDouble(), 1020.0);
        QCOMPARE(nodeNamed(controller(), copies[0]).value(QStringLiteral("y")).toDouble(), 2020.0);
        QVERIFY(hasWire(controller(), copies[0], QStringLiteral("value"), copies[1], QStringLiteral("a")));

        controller().setSelection({lone});
        QVERIFY(controller().cutSelection());
        QVERIFY(nodeNamed(controller(), lone).isEmpty());
        QCOMPARE(controller().paste(0, 0), QStringList{lone});

        controller().moveNodes({number, calc}, 20, -40);
        QCOMPARE(nodeNamed(controller(), number).value(QStringLiteral("x")).toDouble(), 120.0);
        QCOMPARE(nodeNamed(controller(), calc).value(QStringLiteral("y")).toDouble(), 160.0);
        QCOMPARE(nodeNamed(controller(), lone).value(QStringLiteral("x")).toDouble(), 0.0);
    }

    void aboutOpensTheNodesGuideSection()
    {
        QUrl opened;
        controller().setUrlOpener([&](const QUrl &url) {
            opened = url;
            return true;
        });
        QVERIFY(controller().openNodeGuide(QStringLiteral("math.calculate")));
        QCOMPARE(opened.fragment(), QStringLiteral("node-math-calculate"));
        QVERIFY(opened.path().endsWith(QStringLiteral("/docs/karaoke/node-effects")));
    }

    void theInspectorShowsTheLastRunsValues()
    {
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("10-palette.ass"))));
        controller().setSelection({QStringLiteral("palette")});
        QTRY_VERIFY(!controller().inspector().value(QStringLiteral("values")).toList().isEmpty());
        const QVariantMap inspector = controller().inspector();
        QCOMPARE(inspector.value(QStringLiteral("title")).toString(), QStringLiteral("Choose"));
        QCOMPARE(inspector.value(QStringLiteral("valuesLine")).toInt(), controller().sourceNumber());
        QVERIFY(!inspector.value(QStringLiteral("summary")).toString().isEmpty());
    }

    void applyIsOneStepAndReportsItsLines()
    {
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("01-classic-fill.ass"))));
        const std::size_t before = m_session->historySize();
        QVERIFY(controller().apply(false));
        waitForApply();
        QCOMPARE(m_session->historySize(), before + 1);
        QCOMPARE(historyNames(*m_session).back(), std::string("Apply node effect"));
        QCOMPARE(controller().lastApply().value(QStringLiteral("sources")).toInt(), 3);
        QVERIFY(controller().lastApply().value(QStringLiteral("lines")).toInt() > 0);
    }

    void applyRunsOnAThreadAndShowsItsProgress()
    {
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("01-classic-fill.ass"))));
        QSignalSpy progress(&controller(), &NodeEffectsController::applyingChanged);
        QVERIFY(controller().apply(false));
        QVERIFY(controller().applying().contains(QStringLiteral("done")));
        QVERIFY(!controller().canApply());
        QVERIFY(!controller().apply(false));
        waitForApply();
        QVERIFY(progress.count() >= 2);
        QVERIFY(controller().canApply());
    }

    void stopAppliesNothing()
    {
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("01-classic-fill.ass"))));
        const std::size_t before = m_session->historySize();
        QVERIFY(controller().apply(false));
        controller().stopApplying();
        waitForApply();
        QCOMPARE(m_session->historySize(), before);
        QVERIFY(controller().lastApply().isEmpty());
    }

    void aFileChangedWhileApplyingKeepsItsLines()
    {
        const auto dialogue = lineIds(*m_session);
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("01-classic-fill.ass"))));
        QVERIFY(controller().apply(false));
        QVERIFY(setLineText(*m_session, dialogue[2], u8"{\\k20}edited"));
        const std::size_t before = m_session->historySize();
        const auto edited = linesText(*m_session);
        waitForApply();
        QCOMPARE(m_session->historySize(), before);
        QCOMPARE(linesText(*m_session), edited);
        QVERIFY(controller().lastApply().value(QStringLiteral("changedMeanwhile")).toBool());

        QVERIFY(controller().applyAgain());
        waitForApply();
        QCOMPARE(m_session->historySize(), before + 1);
        QCOMPARE(controller().lastApply().value(QStringLiteral("sources")).toInt(), 3);
        QVERIFY(!controller().applyAgain());
    }

    void exportAddsTemplateLinesOrNamesTheNodesThatBlockIt()
    {
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("10-palette.ass"))));
        const std::size_t before = m_session->historySize();
        QVERIFY(controller().exportAsTemplate(false).isEmpty());
        QCOMPARE(m_session->historySize(), before + 1);
        QCOMPARE(historyNames(*m_session).back(), std::string("Export as template lines"));
        const auto templates = std::ranges::count_if(m_session->document().lines(), [](const core::LineRecord *l) {
            return l->comment && l->effect.starts_with(u8"template ");
        });
        QCOMPARE(templates, 2);

        const QString peaks = controller().addNode(QStringLiteral("audio.peaks"), 40, 40);
        QVERIFY(controller().connectPorts(peaks, QStringLiteral("level"), QStringLiteral("place"), QStringLiteral("b")).isEmpty());
        const std::size_t edited = m_session->historySize();
        const QVariantList blockers = controller().exportAsTemplate(false);
        QCOMPARE(blockers.size(), 1);
        QCOMPARE(blockers.front().toMap().value(QStringLiteral("node")).toString(), peaks);
        QCOMPARE(blockers.front().toMap().value(QStringLiteral("viewNode")).toString(), peaks);
        QCOMPARE(m_session->historySize(), edited + 1);
        QCOMPARE(historyNames(*m_session).back(), std::string("Edit graph"));
    }

    void exportRemembersItsFormatAndAKaraOKExportSetsTheModeLine()
    {
        application::MemorySettingsStorage storage;
        application::Settings settings(storage);
        controller().setSettings(&settings);
        QVERIFY(controller().exportKaraOK());
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("10-palette.ass"))));
        QVERIFY(controller().exportAsTemplate(false).isEmpty());
        QVERIFY(!controller().exportKaraOK());
        QCOMPARE(settings.text("nodeEffects.exportFormat"), std::string("stock"));
        QVERIFY(!m_session->document().scriptInfo(u8"Karaoke Templater"));
        QVERIFY(controller().exportAsTemplate(true).isEmpty());
        QVERIFY(controller().exportKaraOK());
        QCOMPARE(m_session->document().scriptInfo(u8"Karaoke Templater"), std::optional<std::u8string>(u8"karaOK"));
        controller().setSettings(nullptr);
    }

    void presetNamesAreGraphNames()
    {
        for (const QVariant &p : controller().presets())
            QVERIFY2(controller().graphNameProblem(p.toMap().value(QStringLiteral("title")).toString()).isEmpty(),
                     qPrintable(p.toMap().value(QStringLiteral("title")).toString()));
    }

    void aPluginsGraphsGroupByPluginAndAddAsOneStep()
    {
        QTemporaryDir dir;
        const QByteArray json = QByteArray::fromStdString(application::graphJson(application::NodeGraph{}).dump());
        QVERIFY(application::parseGraph(json.toStdString()));
        const auto file = [&](const char *name) {
            QFile f(dir.filePath(QLatin1String(name)));
            if (f.open(QIODevice::WriteOnly))
                f.write(json);
            return std::filesystem::path(f.fileName().toStdU16String());
        };
        application::setPluginContent({.graphs = {{"com.example.kit", u8"Kit", u8"Signs", file("signs.json")},
                                                  {"com.example.kit", u8"Kit", u8"Glow", file("glow.json")},
                                                  {"com.example.more", u8"More", u8"Sparkle", file("sparkle.json")}}});
        QSignalSpy changed(&controller(), &NodeEffectsController::libraryChanged);
        controller().pluginContentChanged();
        QCOMPARE(changed.count(), 1);
        const QVariantList groups = controller().pluginLibrary();
        QCOMPARE(groups.size(), 2);
        QCOMPARE(groups[0].toMap().value(QStringLiteral("name")).toString(), QStringLiteral("Kit"));
        const QVariantList kit = groups[0].toMap().value(QStringLiteral("graphs")).toList();
        QCOMPARE(kit.size(), 2);
        QCOMPARE(kit[1].toMap().value(QStringLiteral("title")).toString(), QStringLiteral("Glow"));
        QCOMPARE(groups[1].toMap().value(QStringLiteral("name")).toString(), QStringLiteral("More"));

        const QString signs = kit[0].toMap().value(QStringLiteral("file")).toString();
        const std::size_t before = m_session->historySize();
        QVERIFY(controller().addFromPlugin(signs));
        QCOMPARE(m_session->historySize(), before + 1);
        QCOMPARE(controller().name(), QStringLiteral("Signs"));
        QVERIFY(controller().addFromPlugin(signs));
        QCOMPARE(controller().name(), QStringLiteral("Signs 2"));
        QVERIFY(!controller().addFromPlugin(dir.filePath(QStringLiteral("elsewhere.json"))));
        application::setPluginContent({});
        QVERIFY(!controller().addFromPlugin(signs));
        QVERIFY(controller().pluginLibrary().isEmpty());
    }

    void renameAndDeleteAreUndoSteps()
    {
        QVERIFY(controller().newGraph());
        QVERIFY(controller().renameGraph(QStringLiteral("glow")));
        QCOMPARE(controller().name(), QStringLiteral("glow"));
        QCOMPARE(historyNames(*m_session).back(), std::string("Rename graph"));
        QVERIFY(controller().deleteGraph());
        QVERIFY(!controller().hasGraph());
        QCOMPARE(historyNames(*m_session).back(), std::string("Delete graph"));
    }

    void theLibraryHasAProjectTierAndSnippets()
    {
        QTemporaryDir dir;
        controller().setLibraryFolder(std::filesystem::path(dir.filePath(QStringLiteral("user")).toStdU16String()));
        QCOMPARE(controller().library().size(), 1);
        QVERIFY(!controller().hasProjectLibrary());
        controller().setProjectFolder(std::filesystem::path(dir.filePath(QStringLiteral("show")).toStdU16String()));
        QVERIFY(controller().hasProjectLibrary());
        QCOMPARE(controller().library().front().toMap().value(QStringLiteral("tier")), QStringLiteral("project"));

        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("10-palette.ass"))));
        const QString name = controller().name();
        QSignalSpy confirmed(&controller(), &NodeEffectsController::confirmed);
        QVERIFY(controller().saveToLibrary(QStringLiteral("project")));
        QCOMPARE(confirmed.size(), 1);
        QCOMPARE(confirmed.front().at(0).toString(), QStringLiteral("Saved to this project’s library"));
        QVERIFY(QFile::exists(dir.filePath(QStringLiteral("show/.hikari/node-effects/%1.json").arg(name))));
        QVERIFY(controller().libraryHolds(QStringLiteral("project"), name));
        QVERIFY(!controller().libraryHolds(QStringLiteral("user"), name));
        QVERIFY(controller().saveToLibrary(QStringLiteral("user")));
        QCOMPARE(confirmed.back().at(0).toString(), QStringLiteral("Saved to your library"));

        QVERIFY(!controller().moveInLibrary(QStringLiteral("user"), name));
        QVERIFY(controller().removeFromLibrary(QStringLiteral("user"), name));
        QVERIFY(controller().moveInLibrary(QStringLiteral("project"), name));
        QVERIFY(controller().libraryHolds(QStringLiteral("user"), name));
        QVERIFY(!controller().libraryHolds(QStringLiteral("project"), name));
        QCOMPARE(controller().libraryNameProblem(QStringLiteral("user"), name, QStringLiteral("a/b")).isEmpty(), false);
        QVERIFY(controller().renameInLibrary(QStringLiteral("user"), name, QStringLiteral("Romaji fade")));
        QCOMPARE(controller().snippets().size(), 1);
        QCOMPARE(controller().snippets().front().toMap().value(QStringLiteral("name")), QStringLiteral("Romaji fade"));

        const qsizetype nodes = controller().nodes().size();
        const QString group = controller().addSnippet(QStringLiteral("user"), QStringLiteral("Romaji fade"), 500, 80);
        QCOMPARE(group, QStringLiteral("Romaji_fade"));
        QCOMPARE(controller().nodes().size(), nodes + 1);
        QCOMPARE(controller().selection(), QStringList{group});
        QCOMPARE(nodeNamed(controller(), group).value(QStringLiteral("x")).toDouble(), 500.0);
        QVERIFY(controller().addSnippet(QStringLiteral("project"), QStringLiteral("Romaji fade"), 0, 0).isEmpty());
        QVERIFY(controller().problems().isEmpty());
    }

    void deletingSaysWhatWentWithAnUndo()
    {
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("10-palette.ass"))));
        QSignalSpy confirmed(&controller(), &NodeEffectsController::confirmed);
        const qsizetype nodes = controller().nodes().size();
        const std::size_t before = m_session->historySize();
        const QStringList two = {controller().nodes().at(0).toMap().value(QStringLiteral("id")).toString(),
                                 controller().nodes().at(1).toMap().value(QStringLiteral("id")).toString()};
        controller().setSelection(two);
        controller().removeSelected();
        QCOMPARE(m_session->historySize(), before + 1);
        QCOMPARE(confirmed.size(), 1);
        QVERIFY(confirmed.back().at(0).toString().startsWith(QStringLiteral("Deleted 2 node")));
        QVERIFY(confirmed.back().at(1).toBool());
        QVERIFY(m_session->undo());
        controller().refresh();
        QCOMPARE(controller().nodes().size(), nodes);

        QVERIFY(controller().apply(false));
        waitForApply();
        const int lines = controller().lastApply().value(QStringLiteral("lines")).toInt();
        QVERIFY(lines > 0);
        const QString name = controller().name();
        QVERIFY(controller().deleteGraph());
        QVERIFY(confirmed.back().at(0).toString().startsWith(QStringLiteral("Deleted “%1” and its %2 line").arg(name).arg(lines)));
        QVERIFY(controller().newGraph());
        const QString empty = controller().name();
        QVERIFY(controller().deleteGraph());
        QCOMPARE(confirmed.back().at(0).toString(), QStringLiteral("Deleted “%1”").arg(empty));
    }

    void luaWaitsForTheTemplateEditorsTrustChoice()
    {
        TemplateEditorController editor;
        editor.setSessionSource([this] { return &*m_session; });
        controller().shareTrustWith(&editor);
        QVERIFY(controller().newGraph());
        QVERIFY(controller().trusted());
        const QString lua = controller().addNode(QStringLiteral("lua.code"), 300, 200);
        controller().commit();
        QVERIFY(controller().hasLua());
        QVERIFY(!controller().trusted());
        QVERIFY(!editor.trusted());
        QVERIFY(!controller().canApply());

        QSignalSpy changed(&controller(), &NodeEffectsController::changed);
        controller().trustDocument();
        QVERIFY(editor.trusted());
        QVERIFY(controller().trusted());
        QVERIFY(!changed.isEmpty());

        controller().setField(lua, QStringLiteral("code"), QStringLiteral("out = 2"));
        controller().commit();
        QVERIFY(controller().trusted());
        QVERIFY(editor.trusted());
    }

    void aTrustedLuaNodeRunsInTheHelper()
    {
        TemplateEditorController editor;
        editor.setSessionSource([this] { return &*m_session; });
        controller().shareTrustWith(&editor);
        FortyTwo lua;
        int started = 0;
        controller().setLuaNodes([&]() -> application::LuaNodePort * {
            ++started;
            return &lua;
        });
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("10-palette.ass"))));
        QTRY_VERIFY(!controller().previewLines().isEmpty());
        QCOMPARE(started, 0);

        const QString node = controller().addNode(QStringLiteral("lua.code"), 300, 200);
        controller().setField(node, QStringLiteral("code"), QStringLiteral("out = 42"));
        controller().setField(node, QStringLiteral("outputs"),
                              QVariantList{QVariantMap{{QStringLiteral("name"), QStringLiteral("out")},
                                                       {QStringLiteral("type"), QStringLiteral("Number")}}});
        QVERIFY(controller().connectPorts(node, QStringLiteral("out"), QStringLiteral("place"), QStringLiteral("b")).isEmpty());
        controller().commit();
        QTest::qWait(50);
        QCOMPARE(lua.calls, 0);

        controller().trustDocument();
        QTRY_VERIFY(lua.calls > 0);
        QVERIFY(started > 0);
    }

    void typesettingGraphsRunOnTheTargetLines()
    {
        QCOMPARE(controller().typesettingPresets().size(), qsizetype(application::typesettingGraphs().size()));
        std::vector<core::LineId> dialogue;
        for (const core::LineRecord *l : m_session->document().lines())
            dialogue.push_back(l->id);
        controller().setTargetLines({dialogue[0], dialogue[2]});
        QVERIFY(controller().addTypesettingGraph(1));
        QVERIFY(controller().typesetting());
        QCOMPARE(controller().sources().size(), qsizetype(dialogue.size()));
        QCOMPARE(controller().chosenCount(), 2);
        QVERIFY(controller().problems().isEmpty());
        QTRY_VERIFY(!controller().previewLines().isEmpty());
        controller().commit();
        const std::size_t before = m_session->historySize();
        QVERIFY(controller().apply(false));
        waitForApply();
        QCOMPARE(m_session->historySize(), before + 1);
        QCOMPARE(historyNames(*m_session).back(), std::string("Apply node effect"));
        QCOMPARE(controller().lastApply().value(QStringLiteral("sources")).toInt(), 2);
        const auto lines = m_session->document().lines();
        const auto at = std::ranges::find_if(lines, [&](const core::LineRecord *l) { return l->id == dialogue[2]; });
        QVERIFY(at != lines.end() && (*at)->comment);
        QVERIFY(application::isGeneratedBy(**(at + 1), u8"Typewriter"));
    }

    void thePreviewMovesToAChosenLineWhenTheChoiceChanges()
    {
        const auto dialogue = lineIds(*m_session);
        m_session->setSelection({dialogue[1], {dialogue[1]}, {}, {}});
        controller().refresh();
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        QCOMPARE(controller().chosenCount(), 0);
        QCOMPARE(controller().source(), qulonglong(dialogue[1].value));

        controller().setChosen({qulonglong(dialogue[3].value)}, true);
        QCOMPARE(controller().source(), qulonglong(dialogue[3].value));

        controller().setSource(qulonglong(dialogue[0].value));
        controller().refresh();
        QCOMPARE(controller().source(), qulonglong(dialogue[0].value));

        controller().setChosen({qulonglong(dialogue[1].value)}, true);
        QCOMPARE(controller().source(), qulonglong(dialogue[1].value));
    }

    void theChoiceIsPartOfTheGraphAndFollowsItsLines()
    {
        const auto dialogue = lineIds(*m_session);
        controller().setTargetLines({dialogue[0]});
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        const std::size_t before = m_session->historySize();
        controller().setChosen({qulonglong(dialogue[2].value)}, true);
        QCOMPARE(controller().chosenCount(), 2);
        controller().commit();
        QCOMPARE(m_session->historySize(), before + 1);
        QCOMPARE(historyNames(*m_session).back(), std::string("Edit graph"));
        const core::LineId graphLine{controller().current()};
        const std::u8string &text = lineOf(m_session->document(), graphLine)->text;
        const auto graph = application::parseGraph(std::string(text.begin(), text.end()));
        QVERIFY(graph);
        QCOMPARE(graph->sources.size(), std::size_t(2));
        QVERIFY(graph->sources[1] == application::lineRef(*lineOf(m_session->document(), dialogue[2])));

        QVERIFY(setLineText(*m_session, dialogue[2], u8"{\\k20}edited"));
        controller().refresh();
        QCOMPARE(controller().chosenCount(), 2);
        NodeEffectsController reopened;
        reopened.setSessionSource([this] { return &*m_session; });
        reopened.setShown(true);
        QCOMPARE(reopened.chosenCount(), 2);
        QCOMPARE(reopened.chosenNotFound(), 0);

        QVERIFY(m_session->undo());
        QVERIFY(m_session->undo());
        controller().refresh();
        QCOMPARE(controller().chosenCount(), 1);
    }

    void referencesThatMatchNoLineAreCountedUntilTheChoiceChanges()
    {
        const auto dialogue = lineIds(*m_session);
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("01-classic-fill.ass"))));
        const core::LineId graphLine{controller().current()};
        const std::u8string &text = lineOf(m_session->document(), graphLine)->text;
        auto graph = application::parseGraph(std::string(text.begin(), text.end()));
        QVERIFY(graph);
        graph->skip = {application::GraphLineRef{"0:09:00.00", "0:09:01.00", "Romaji", "0123456789abcdef"},
                       application::lineRef(*lineOf(m_session->document(), dialogue[1]))};
        QVERIFY(application::editGraph(*m_session, graphLine, *graph).has_value());
        controller().refresh();
        QCOMPARE(controller().sources().size(), 3);
        QCOMPARE(controller().chosenCount(), 2);
        QCOMPARE(controller().chosenNotFound(), 1);
        controller().chooseStyle(QString());
        QCOMPARE(controller().chosenCount(), 3);
        QCOMPARE(controller().chosenNotFound(), 0);
        controller().clearChosen();
        QCOMPARE(controller().chosenCount(), 0);
        QVERIFY(!controller().canApply());
    }

    void aKaraokeGraphAppliesOnlyToItsTickedLines()
    {
        const auto dialogue = lineIds(*m_session);
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("01-classic-fill.ass"))));
        QVERIFY(controller().apply(false));
        waitForApply();
        controller().setChosen({qulonglong(dialogue[1].value)}, false);
        QCOMPARE(controller().chosenCount(), 2);
        controller().commit();
        const auto outputOf = [&](core::LineId source) {
            return std::ranges::count_if(m_session->document().lines(),
                                         [&](const core::LineRecord *l) { return l->generatedFrom == source; });
        };
        const auto keptBefore = outputOf(dialogue[1]);
        QVERIFY(setLineText(*m_session, dialogue[0], u8"{\\k40}ki{\\k35}ra"));
        controller().refresh();
        QVERIFY(controller().apply(false));
        waitForApply();
        QCOMPARE(controller().lastApply().value(QStringLiteral("sources")).toInt(), 2);
        QCOMPARE(outputOf(dialogue[1]), keptBefore);
    }

    void useTheGridsSelectionTicksTheLinesSelectedBeforeTheModeOpened()
    {
        const auto dialogue = lineIds(*m_session);
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        controller().setShown(false);
        m_session->setSelection({dialogue[1], {dialogue[1], dialogue[3]}, {}, {}});
        controller().setShown(true);
        m_session->setSelection({dialogue[0], {dialogue[0]}, {}, {}});
        controller().refresh();
        QVERIFY(controller().canUseGridSelection());
        controller().useGridSelection();
        QCOMPARE(controller().chosenCount(), 2);
        QVERIFY(!controller().canUseGridSelection());
    }

    void applyAtThePlayheadRunsOnTheLineUnderIt()
    {
        const auto dialogue = lineIds(*m_session);
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("01-classic-fill.ass"))));
        QVERIFY(!controller().applyAt(7800));
        QVERIFY(controller().applyAt(5500));
        waitForApply();
        QCOMPARE(controller().lastApply().value(QStringLiteral("sources")).toInt(), 1);
        QVERIFY(lineOf(m_session->document(), dialogue[1])->comment);
        QVERIFY(!lineOf(m_session->document(), dialogue[0])->comment);
    }

    void anUndoUnderAPendingEditIsNotOverwritten()
    {
        QVERIFY(controller().newGraph());
        const QString random = controller().addNode(QStringLiteral("math.random"), 400, 40);
        controller().commit();
        const std::size_t before = m_session->historyCursor();
        controller().moveNode(random, 600, 300);
        QVERIFY(m_session->undo());
        controller().refresh();
        QVERIFY(nodeNamed(controller(), random).isEmpty());
        controller().commit();
        QCOMPARE(m_session->historyCursor(), before - 1);
        QVERIFY(m_session->canRedo());
        controller().refresh();
        QVERIFY(nodeNamed(controller(), random).isEmpty());
    }

    void aCommitBeforeUndoMakesOneUndoTakeBackTheLastGraphEdit()
    {
        QVERIFY(controller().newGraph());
        const QString random = controller().addNode(QStringLiteral("math.random"), 400, 40);
        controller().commit();
        controller().moveNode(random, 600, 300);
        controller().commit();
        QVERIFY(m_session->undo());
        controller().refresh();
        QCOMPARE(nodeNamed(controller(), random).value(QStringLiteral("x")).toDouble(), 400.0);
    }

    void aLineEditUnderAPendingEditIsNotOverwritten()
    {
        QVERIFY(controller().newGraph());
        const QString random = controller().addNode(QStringLiteral("math.random"), 400, 40);
        controller().commit();
        const core::LineId graphLine{controller().current()};
        controller().moveNode(random, 600, 300);
        const std::u8string typed = lineOf(m_session->document(), graphLine)->text + u8" ";
        QVERIFY(setLineText(*m_session, graphLine, typed));
        controller().commit();
        QCOMPARE(lineOf(m_session->document(), graphLine)->text, typed);
        QCOMPARE(historyNames(*m_session).back(), std::string("Edit Line"));
    }

    void anEditElsewhereKeepsThePendingEdit()
    {
        const core::LineId other = lineIds(*m_session).front();
        QVERIFY(controller().newGraph());
        const QString random = controller().addNode(QStringLiteral("math.random"), 400, 40);
        controller().commit();
        controller().moveNode(random, 600, 300);
        QVERIFY(setLineText(*m_session, other, u8"hello"));
        controller().refresh();
        controller().commit();
        QCOMPARE(lineOf(m_session->document(), other)->text, std::u8string(u8"hello"));
        QCOMPARE(historyNames(*m_session).back(), std::string("Edit graph"));
        QCOMPARE(nodeNamed(controller(), random).value(QStringLiteral("x")).toDouble(), 600.0);
    }

    void aTypesettingGraphPreviewsTheLinesItWasAppliedTo()
    {
        const auto dialogue = lineIds(*m_session);
        controller().setTargetLines({dialogue[1]});
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        QVERIFY(controller().apply(false));
        waitForApply();

        NodeEffectsController reopened;
        reopened.setSessionSource([this] { return &*m_session; });
        reopened.setEditable(true);
        reopened.setDelays(0, 60000);
        reopened.setShown(true);
        QVERIFY(reopened.typesetting());
        QCOMPARE(reopened.source(), qulonglong(dialogue[1].value));
        QVERIFY(reopened.previewBlocked().isEmpty());
        QTRY_VERIFY(!reopened.previewLines().isEmpty());
        QVERIFY(reopened.videoPreview());
    }

    void thePreviewFollowsTheGridsLineWhenItIsASource()
    {
        const auto dialogue = lineIds(*m_session);
        controller().setTargetLines({dialogue[0], dialogue[3]});
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        QCOMPARE(controller().source(), qulonglong(dialogue[0].value));
        QSignalSpy preview(&controller(), &NodeEffectsController::previewChanged);
        m_session->setSelection({dialogue[3], {dialogue[3]}, {}, {}});
        controller().refresh();
        QCOMPARE(controller().source(), qulonglong(dialogue[3].value));
        QVERIFY(!preview.isEmpty());
        m_session->setSelection({dialogue[2], {dialogue[2]}, {}, {}});
        controller().refresh();
        QCOMPARE(controller().source(), qulonglong(dialogue[3].value));
    }

    void withNoChosenLinesATypesettingGraphPreviewsOnTheGridsLine()
    {
        const auto dialogue = lineIds(*m_session);
        m_session->setSelection({dialogue[2], {dialogue[2]}, {}, {}});
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        QCOMPARE(controller().chosenCount(), 0);
        QCOMPARE(controller().source(), qulonglong(dialogue[2].value));
        QTRY_VERIFY(controller().videoPreview());
        QCOMPARE(controller().previewBlocked(), QStringLiteral("noSource"));
        QVERIFY(!controller().canApply());
        m_session->setSelection({dialogue[0], {dialogue[0]}, {}, {}});
        controller().refresh();
        QCOMPARE(controller().source(), qulonglong(dialogue[0].value));
        TemplateEditorController editor;
        editor.setSessionSource([this] { return &*m_session; });
        controller().shareTrustWith(&editor);
        controller().addNode(QStringLiteral("lua.code"), 300, 200);
        controller().commit();
        QCOMPARE(controller().previewBlocked(), QStringLiteral("untrusted"));
    }

    void aValueChangeRunsThePreviewAgain()
    {
        const auto dialogue = lineIds(*m_session);
        controller().setTargetLines({dialogue[0]});
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        QTRY_VERIFY(!controller().previewLines().isEmpty());
        const qsizetype before = controller().previewLines().size();
        QSignalSpy video(&controller(), &NodeEffectsController::videoChanged);
        controller().setField(QStringLiteral("step"), QStringLiteral("value"), 1000);
        QTRY_VERIFY(controller().previewLines().size() < before);
        QVERIFY(!video.isEmpty());
        QVERIFY(!controller().previewKept());
    }

    void theVideoShowsTheSourceAsApplyLeavesIt()
    {
        const auto dialogue = lineIds(*m_session);
        controller().setTargetLines({dialogue[0]});
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        QTRY_VERIFY(controller().videoPreview());
        const auto shown = controller().videoDocument(m_session->document());
        QVERIFY(shown);
        QVERIFY(lineOf(*shown, dialogue[0])->comment);
        QVERIFY(!lineOf(*shown, dialogue[1])->comment);
    }

    void withoutPlayResThePreviewSaysWhatApplyWritesAndCanSetIt()
    {
        core::Document bare = m_session->document();
        QVERIFY(bare.removeScriptInfo(u8"PlayResX") && bare.removeScriptInfo(u8"PlayResY"));
        m_session.emplace(std::move(bare));
        const auto dialogue = lineIds(*m_session);
        controller().setTargetLines({dialogue[0]});
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        QTRY_VERIFY(controller().videoPreview());
        QCOMPARE(controller().previewResolution(), QSize(384, 288));
        const auto shown = controller().videoDocument(m_session->document());
        QVERIFY(shown);
        QCOMPARE(application::writtenScriptResolution(*shown), (application::Resolution{384, 288}));
        QVERIFY(application::lacksScriptResolution(application::writtenScriptResolution(m_session->document())));

        controller().setScriptResolution();
        QCOMPARE(historyNames(*m_session).back(), std::string(application::kScriptResolutionStep));
        QCOMPARE(application::writtenScriptResolution(m_session->document()), (application::Resolution{384, 288}));
        QTRY_VERIFY(controller().previewResolution().isEmpty());
    }

    void withPlayResThePreviewNamesNoSize()
    {
        controller().setTargetLines({lineIds(*m_session)[0]});
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        QTRY_VERIFY(controller().videoPreview());
        QVERIFY(controller().previewResolution().isEmpty());
    }

    void theBadgeSaysWhyThereIsNoPreview()
    {
        const auto dialogue = lineIds(*m_session);
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        QCOMPARE(controller().source(), qulonglong(0));
        QCOMPARE(controller().previewBlocked(), QStringLiteral("noSource"));
        QVERIFY(!controller().videoPreview());

        controller().setTargetLines({dialogue[0]});
        controller().disconnectInput(QStringLiteral("emit"), QStringLiteral("units"));
        controller().commit();
        QTRY_COMPARE(controller().previewBlocked(), QStringLiteral("problems"));

        TemplateEditorController editor;
        editor.setSessionSource([this] { return &*m_session; });
        controller().shareTrustWith(&editor);
        controller().addNode(QStringLiteral("lua.code"), 300, 200);
        controller().commit();
        QCOMPARE(controller().previewBlocked(), QStringLiteral("untrusted"));

        controller().setPreviewOnVideo(false);
        QVERIFY(controller().previewBlocked().isEmpty());
    }

    void untrustedLuaListsNoPreviewLines()
    {
        const auto dialogue = lineIds(*m_session);
        controller().setTargetLines({dialogue[0]});
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        QTRY_VERIFY(!controller().previewLines().isEmpty());

        TemplateEditorController editor;
        editor.setSessionSource([this] { return &*m_session; });
        controller().shareTrustWith(&editor);
        controller().addNode(QStringLiteral("lua.code"), 300, 200);
        controller().commit();
        QCOMPARE(controller().previewBlocked(), QStringLiteral("untrusted"));
        QVERIFY(controller().previewLines().isEmpty());
        QVERIFY(!controller().previewKept());
    }

    void groupingAndEnteringAGroup()
    {
        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("10-palette.ass"))));
        controller().setSelection({QStringLiteral("place"), QStringLiteral("palette")});
        QVERIFY(controller().groupSelection());
        controller().commit();
        const QString group = controller().selected();
        QVERIFY(nodeNamed(controller(), group).value(QStringLiteral("group")).toBool());
        QVERIFY(controller().enterGroup(group));
        QCOMPARE(controller().path(), QStringList{group});
        QVERIFY(!nodeNamed(controller(), QStringLiteral("palette")).isEmpty());
        QVERIFY(controller().leaveGroup());
        QVERIFY(controller().path().isEmpty());
        QVERIFY(controller().problems().isEmpty());
    }

    void movePathExpressionCountsAsLuaForTrustAndLuaNodes()
    {
        TemplateEditorController editor;
        editor.setSessionSource([this] { return &*m_session; });
        controller().shareTrustWith(&editor);
        QVERIFY(controller().newGraph());

        const QString mv = controller().addNode(QStringLiteral("tags.move"), 200, 100);
        QVERIFY(!controller().hasLua());
        QVERIFY(controller().luaNodes().isEmpty());

        controller().setSelection({mv});
        QVERIFY(controller().setSelectedField(QStringLiteral("mode"), QStringLiteral("pieces")));
        QVERIFY(controller().setSelectedField(QStringLiteral("path"), QStringLiteral("0, 0, 100, 0")));
        QVERIFY(!controller().hasLua());
        QVERIFY(controller().luaNodes().isEmpty());
        QVERIFY(controller().trusted());

        QVERIFY(controller().setSelectedField(QStringLiteral("path_expression"), QStringLiteral("u.x + t * 50, u.y")));
        QVERIFY(controller().hasLua());
        QCOMPARE(controller().luaNodes(), QStringList{mv});
        QVERIFY(!controller().trusted());
        QVERIFY(controller().inspector().value(QStringLiteral("lua")).toBool());
        QVERIFY(nodeNamed(controller(), mv).value(QStringLiteral("lua")).toBool());

        QVERIFY(controller().setSelectedField(QStringLiteral("path_expression"), QString()));
        QVERIFY(!controller().hasLua());
        QVERIFY(controller().luaNodes().isEmpty());
        QVERIFY(controller().trusted());
    }

    void audioPeaksWithoutAudioIsAWarningAndStillPreviews()
    {
        const auto presets = controller().presets();
        const auto pulse = std::ranges::find_if(presets, [](const QVariant &p) {
            return p.toMap().value(QStringLiteral("title")).toString() == QStringLiteral("Audio pulse");
        });
        QVERIFY(pulse != presets.end());
        QVERIFY(controller().addPreset(pulse->toMap().value(QStringLiteral("index")).toInt()));
        QTRY_VERIFY(!controller().problems().isEmpty());
        const QVariantMap problem = controller().problems().first().toMap();
        QCOMPARE(problem.value(QStringLiteral("severity")).toString(), QStringLiteral("warning"));
        QCOMPARE(problem.value(QStringLiteral("message")).toString(), QStringLiteral("No audio to read, so the levels are 0."));
        QVERIFY(controller().canApply());
        QVERIFY(controller().previewBlocked().isEmpty());
        QTRY_VERIFY(!controller().previewLines().isEmpty());
        const QVariantMap peak = nodeNamed(controller(), QStringLiteral("peak"));
        QVERIFY(peak.value(QStringLiteral("problem")).toBool());
        QCOMPARE(peak.value(QStringLiteral("problemSeverity")).toString(), QStringLiteral("warning"));
        QVERIFY(controller().apply(false));
        waitForApply();
        QVERIFY(!controller().lastApply().value(QStringLiteral("failed")).toBool());
        QVERIFY(controller().lastApply().value(QStringLiteral("lines")).toInt() > 0);
    }

    void errorAndWarningBlockApplyAndPreview()
    {
        controller().setShown(false);
        const auto presets = controller().presets();
        const auto pulse = std::ranges::find_if(presets, [](const QVariant &p) {
            return p.toMap().value(QStringLiteral("title")).toString() == QStringLiteral("Audio pulse");
        });
        QVERIFY(pulse != presets.end());
        QVERIFY(controller().addPreset(pulse->toMap().value(QStringLiteral("index")).toInt()));
        const QString bad = controller().addNode(QStringLiteral("math.calculate"), 0, 0);
        QVERIFY(!bad.isEmpty());
        controller().setField(bad, QStringLiteral("op"), QStringLiteral("square_root"));
        controller().setField(bad, QStringLiteral("a"), -1.0);
        QCOMPARE(controller().connectPorts(bad, QStringLiteral("result"), QStringLiteral("grow"), QStringLiteral("b")), QString());
        controller().setShown(true);
        QTRY_COMPARE(controller().problems().size(), 2);
        QStringList severities;
        for (const QVariant &p : controller().problems())
            severities << p.toMap().value(QStringLiteral("severity")).toString();
        QVERIFY(severities.contains(QStringLiteral("error")));
        QVERIFY(severities.contains(QStringLiteral("warning")));
        QTRY_VERIFY(!controller().canApply());
        QCOMPARE(controller().previewBlocked(), QStringLiteral("problems"));
        QVERIFY(controller().previewLines().isEmpty());
        QCOMPARE(nodeNamed(controller(), bad).value(QStringLiteral("problemSeverity")).toString(), QStringLiteral("error"));
        QCOMPARE(nodeNamed(controller(), QStringLiteral("peak")).value(QStringLiteral("problemSeverity")).toString(),
                 QStringLiteral("warning"));
    }

    void bypassedNodeDoesNotBlockApplyOrPreview()
    {
        QVERIFY(controller().addPreset(0));
        QString tagNode;
        for (const QVariant &n : controller().nodes()) {
            const QVariantMap m = n.toMap();
            if (m.value(QStringLiteral("type")).toString().startsWith(QStringLiteral("tags."))) {
                tagNode = m.value(QStringLiteral("id")).toString();
                break;
            }
        }
        QVERIFY(!tagNode.isEmpty());
        controller().setBypassed({tagNode}, true);
        QTRY_VERIFY(nodeNamed(controller(), tagNode).value(QStringLiteral("bypass")).toBool());
        QTRY_VERIFY(!controller().previewLines().isEmpty());
        QVERIFY(controller().problems().isEmpty());
        QVERIFY(controller().canApply());
        QVERIFY(controller().previewBlocked().isEmpty());
    }

    void buildExportShowsFontNoticeAndRespectsLuaTrust()
    {
        TemplateEditorController editor;
        editor.setSessionSource([this] { return &*m_session; });
        controller().shareTrustWith(&editor);
        QVERIFY(controller().newGraph());

        const QString build = controller().addNode(QStringLiteral("output.build"), 220, 0);
        QCOMPARE(controller().connectPorts(QStringLiteral("syl"), QStringLiteral("units"), build, QStringLiteral("units")), QString());
        QCOMPARE(controller().connectPorts(build, QStringLiteral("units"), QStringLiteral("emit"), QStringLiteral("units")), QString());

        QVERIFY(controller().exportNotice().isEmpty());
        QVERIFY(controller().exportAsTemplate(false).isEmpty());
        QCOMPARE(controller().exportNotice(),
                 QStringLiteral("Exported 3 template line(s). Text is measured with HikariSub’s fonts; in Aegisub, pieces may sit slightly differently."));

        controller().dismissExportNotice();
        QVERIFY(controller().exportNotice().isEmpty());

        const QString mv = controller().addNode(QStringLiteral("tags.move"), 110, 120);
        controller().setSelection({mv});
        QVERIFY(controller().setSelectedField(QStringLiteral("mode"), QStringLiteral("pieces")));
        QVERIFY(controller().setSelectedField(QStringLiteral("path_expression"), QStringLiteral("u.x + t * 50, u.y")));
        QCOMPARE(controller().connectPorts(mv, QStringLiteral("tags"), build, QStringLiteral("tags")), QString());
        QVERIFY(!controller().trusted());

        const QVariantList blockers = controller().exportAsTemplate(false);
        QCOMPARE(blockers.size(), 1);
        QCOMPARE(blockers.front().toMap().value(QStringLiteral("node")).toString(), mv);
        QVERIFY(controller().exportNotice().isEmpty());

        controller().trustDocument();
        QVERIFY(controller().trusted());
        QVERIFY(controller().exportAsTemplate(false).isEmpty());
        QVERIFY(!controller().exportNotice().isEmpty());

        QVERIFY(controller().addPreset(presetIndex(QStringLiteral("10-palette.ass"))));
        QVERIFY(controller().exportNotice().isEmpty());
        QVERIFY(controller().exportAsTemplate(false).isEmpty());
        QVERIFY(controller().exportNotice().isEmpty());
    }
};

QTEST_MAIN(NodeEffectsControllerTests)
#include "node_effects_controller_tests.moc"
