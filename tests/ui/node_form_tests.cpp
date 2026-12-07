#include "node_effects_controller.h"
#include "settings_store.h"
#include "template_editor_controller.h"
#include "theme.h"

#include "hikari/application/edit_session.h"
#include "hikari/application/node_catalogue.h"
#include "hikari/application/node_graph_editing.h"
#include "hikari/core/ass_load.h"

#include <QAccessible>
#include <QDir>
#include <QGuiApplication>
#include <QJSEngine>
#include <QPalette>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQmlExtensionPlugin>
#include <QQuickItem>
#include <QQuickView>
#include <QTranslator>
#include <QtTest>

#include <cstring>
#include <optional>

Q_IMPORT_QML_PLUGIN(Hikari_UiPlugin)

using namespace hikari;
using ui::NodeEffectsController;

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

QVariantMap formField(const NodeEffectsController &c, const QString &name)
{
    for (const QVariant &f : c.form().value(QStringLiteral("fields")).toList())
        if (f.toMap().value(QStringLiteral("name")).toString() == name)
            return f.toMap();
    return {};
}

QVariant stored(NodeEffectsController &c, const QString &node, const QString &field)
{
    const QStringList kept = c.selection();
    c.setSelection({node});
    QVariant out;
    for (const QVariant &f : c.inspector().value(QStringLiteral("fields")).toList())
        if (f.toMap().value(QStringLiteral("name")).toString() == field)
            out = f.toMap().value(QStringLiteral("value"));
    c.setSelection(kept);
    return out;
}

}

class NodeFormTests : public QObject {
    Q_OBJECT

    std::optional<application::EditSession> m_session;
    std::unique_ptr<NodeEffectsController> m_controller;
    std::unique_ptr<QQuickView> m_view;

    NodeEffectsController &controller() { return *m_controller; }

    static QQuickItem *named(QQuickItem *from, const QString &name)
    {
        if (!from || from->objectName() == name)
            return from;
        for (QQuickItem *child : from->childItems())
            if (QQuickItem *found = named(child, name))
                return found;
        return nullptr;
    }

    QQuickItem *item(const QString &name) const
    {
        return m_view ? named(m_view->rootObject(), name) : nullptr;
    }

    void showPanel()
    {
        m_view = std::make_unique<QQuickView>();
        m_view->setInitialProperties({{QStringLiteral("controller"), QVariant::fromValue(m_controller.get())}});
        m_view->loadFromModule("Hikari.Ui", "NodeInspector");
        QVERIFY2(m_view->rootObject(), qPrintable(m_view->errors().isEmpty() ? QString() : m_view->errors().front().toString()));
        m_view->setResizeMode(QQuickView::SizeRootObjectToView);
        m_view->resize(340, 640);
        m_view->show();
        QVERIFY(QTest::qWaitForWindowExposed(m_view.get()));
    }

private slots:
    void initTestCase() { ui::theme::chooseControlsStyle(); }

    void init()
    {
        m_session.emplace(fixture());
        m_controller = std::make_unique<NodeEffectsController>();
        m_controller->setSessionSource([this] { return &*m_session; });
        m_controller->setEditable(true);
        m_controller->setDelays(0, 60000);
        m_controller->setShown(true);
        QVERIFY(m_controller->newGraph());
        QTest::failOnWarning(QRegularExpression(QStringLiteral("Binding loop")));
    }

    void cleanup()
    {
        m_view.reset();
        m_controller.reset();
        application::setPluginNodes({}, {});
        m_session.reset();
    }

    void calculateShowsOnlyTheInputsItsOperationReadsUnderTheirNames()
    {
        const QString calc = controller().addNode(QStringLiteral("math.calculate"), 0, 0);
        controller().setSelection({calc});
        const auto names = [&] {
            QStringList out;
            for (const QVariant &f : controller().form().value(QStringLiteral("fields")).toList())
                out << f.toMap().value(QStringLiteral("name")).toString();
            return out;
        };
        const auto cardInputs = [&] {
            QStringList out;
            for (const QVariant &n : controller().nodes())
                if (n.toMap().value(QStringLiteral("id")).toString() == calc)
                    for (const QVariant &i : n.toMap().value(QStringLiteral("inputs")).toList())
                        out << i.toMap().value(QStringLiteral("name")).toString();
            return out;
        };
        QCOMPARE(names(), (QStringList{QStringLiteral("op"), QStringLiteral("a"), QStringLiteral("b")}));
        QCOMPARE(cardInputs(), (QStringList{QStringLiteral("a"), QStringLiteral("b")}));
        QVERIFY(!formField(controller(), QStringLiteral("a")).contains(QStringLiteral("label")));
        QCOMPARE(formField(controller(), QStringLiteral("op")).value(QStringLiteral("note")).toString(), QStringLiteral("A plus B."));

        QVERIFY(controller().setSelectedField(QStringLiteral("op"), QStringLiteral("map_range")));
        QCOMPARE(names(), (QStringList{QStringLiteral("op"), QStringLiteral("a"), QStringLiteral("b"), QStringLiteral("c"),
                                       QStringLiteral("d"), QStringLiteral("e")}));
        QCOMPARE(formField(controller(), QStringLiteral("b")).value(QStringLiteral("label")).toString(), QStringLiteral("from low"));
        QCOMPARE(formField(controller(), QStringLiteral("op")).value(QStringLiteral("note")).toString(),
                 QStringLiteral("Moves Value from one range to the same place in another."));
        showPanel();
        QTRY_VERIFY(item(QStringLiteral("nodeField_bLabel")));
        QTRY_COMPARE(item(QStringLiteral("nodeField_bLabel"))->property("text").toString(), QStringLiteral("From low"));
        QTRY_VERIFY(!item(QStringLiteral("nodeField_bLabel"))->property("truncated").toBool());
        QQuickItem *port = item(QStringLiteral("nodeField_bPort"));
        QVERIFY(port && port->isVisible());
        QCOMPARE(port->property("text").toString(), QStringLiteral("b"));
        QVERIFY(item(QStringLiteral("nodeField_aPort"))->isVisible());
        QQuickItem *note = item(QStringLiteral("nodeField_opNote"));
        QVERIFY(note && note->isVisible());
        QCOMPARE(note->property("text").toString(), QStringLiteral("Moves Value from one range to the same place in another."));
        QVERIFY(!item(QStringLiteral("nodeField_aNote"))->isVisible());

        QVERIFY(controller().setSelectedField(QStringLiteral("op"), QStringLiteral("add")));
        QTRY_VERIFY(item(QStringLiteral("nodeField_aPort")) && !item(QStringLiteral("nodeField_aPort"))->isVisible());
        const QString index = controller().addNode(QStringLiteral("units.info"), -200, 0);
        QVERIFY(controller().connectPorts(index, QStringLiteral("i"), calc, QStringLiteral("c")).isEmpty());
        QCOMPARE(cardInputs(), (QStringList{QStringLiteral("a"), QStringLiteral("b"), QStringLiteral("c")}));

        const QString other = controller().addNode(QStringLiteral("math.calculate"), 0, 200);
        controller().setSelection({other});
        QVERIFY(controller().setSelectedField(QStringLiteral("op"), QStringLiteral("clamp")));
        controller().setSelection({calc, other});
        QCOMPARE(names(), (QStringList{QStringLiteral("op"), QStringLiteral("a"), QStringLiteral("b"), QStringLiteral("c")}));
        QVERIFY(!formField(controller(), QStringLiteral("b")).contains(QStringLiteral("label")));
        QVERIFY(!formField(controller(), QStringLiteral("op")).contains(QStringLiteral("note")));
    }

    void aFieldShowsItsRangeAndRefusesValuesOutsideIt()
    {
        const QString random = controller().addNode(QStringLiteral("math.random"), 0, 0);
        controller().setSelection({random});
        const QVariantMap step = formField(controller(), QStringLiteral("step"));
        QCOMPARE(step.value(QStringLiteral("range")).toString(), QStringLiteral("At least 0"));
        QCOMPARE(controller().fieldRefusal(QStringLiteral("step"), -1), QStringLiteral("At least 0"));
        QCOMPARE(controller().fieldRefusal(QStringLiteral("step"), QStringLiteral("many")), QStringLiteral("Enter a number"));
        QVERIFY(!controller().setSelectedField(QStringLiteral("step"), -1));
        QCOMPARE(stored(controller(), random, QStringLiteral("step")).toDouble(), 0.0);
        QVERIFY(controller().setSelectedField(QStringLiteral("step"), QStringLiteral("0.5")));
        QCOMPARE(stored(controller(), random, QStringLiteral("step")).toDouble(), 0.5);
    }

    void alphaIsBetweenZeroAnd255AndTimeShowsMilliseconds()
    {
        const QString tag = controller().addNode(QStringLiteral("tags.tag"), 0, 0);
        controller().setSelection({tag});
        QVERIFY(controller().setSelectedField(QStringLiteral("tag"), QStringLiteral("alpha")));
        QCOMPARE(formField(controller(), QStringLiteral("alpha")).value(QStringLiteral("range")).toString(), QStringLiteral("0 – 255"));
        QCOMPARE(controller().fieldRefusal(QStringLiteral("alpha"), 300), QStringLiteral("Between 0 and 255"));
        QVERIFY(controller().setSelectedField(QStringLiteral("tag"), QStringLiteral("1c")));
        QCOMPARE(controller().fieldRefusal(QStringLiteral("colour"), QStringLiteral("red")), QStringLiteral("Enter a colour as #RRGGBB"));
        QVERIFY(controller().fieldRefusal(QStringLiteral("colour"), QStringLiteral("#A6E3E9")).isEmpty());
        const QString fade = controller().addNode(QStringLiteral("tags.fade"), 0, 100);
        controller().setSelection({fade});
        QCOMPARE(formField(controller(), QStringLiteral("fade_in")).value(QStringLiteral("unit")).toString(), QStringLiteral("ms"));
        const QString strips = controller().addNode(QStringLiteral("units.clip_gradient"), 0, 200);
        controller().setSelection({strips});
        QCOMPARE(formField(controller(), QStringLiteral("padding")).value(QStringLiteral("unit")).toString(), QStringLiteral("px"));
    }

    void aChangedFieldResetsToItsDefaultInTheSameStep()
    {
        const QString fade = controller().addNode(QStringLiteral("tags.fade"), 0, 0);
        controller().setSelection({fade});
        controller().commit();
        const std::size_t before = m_session->historySize();
        QVERIFY(!formField(controller(), QStringLiteral("fade_in")).value(QStringLiteral("changed")).toBool());
        QVERIFY(controller().setSelectedField(QStringLiteral("fade_in"), 150));
        QVERIFY(formField(controller(), QStringLiteral("fade_in")).value(QStringLiteral("changed")).toBool());
        controller().resetSelectedField(QStringLiteral("fade_in"));
        QVERIFY(!formField(controller(), QStringLiteral("fade_in")).value(QStringLiteral("changed")).toBool());
        QCOMPARE(formField(controller(), QStringLiteral("fade_in")).value(QStringLiteral("value")).toDouble(), 0.0);
        controller().commit();
        QCOMPARE(m_session->historySize(), before + 1);
        QCOMPARE(m_session->history().back().name, std::string("Edit graph"));
    }

    void severalNodesOfOneTypeEditTogetherAndShowMixed()
    {
        const QString a = controller().addNode(QStringLiteral("tags.fade"), 0, 0);
        const QString b = controller().addNode(QStringLiteral("tags.fade"), 0, 100);
        controller().setSelection({a});
        QVERIFY(controller().setSelectedField(QStringLiteral("fade_in"), 150));
        controller().setSelection({a, b});
        const QVariantMap form = controller().form();
        QCOMPARE(form.value(QStringLiteral("count")).toInt(), 2);
        QVERIFY(form.value(QStringLiteral("oneType")).toBool());
        QVERIFY(!form.contains(QStringLiteral("wired")));
        QVERIFY(formField(controller(), QStringLiteral("fade_in")).value(QStringLiteral("mixed")).toBool());
        QVERIFY(!formField(controller(), QStringLiteral("fade_out")).value(QStringLiteral("mixed")).toBool());
        QVERIFY(controller().setSelectedField(QStringLiteral("fade_in"), 80));
        QCOMPARE(stored(controller(), a, QStringLiteral("fade_in")).toDouble(), 80.0);
        QCOMPARE(stored(controller(), b, QStringLiteral("fade_in")).toDouble(), 80.0);
        QVERIFY(!formField(controller(), QStringLiteral("fade_in")).value(QStringLiteral("mixed")).toBool());
    }

    void mixedTypesShowNoFields()
    {
        const QString a = controller().addNode(QStringLiteral("tags.fade"), 0, 0);
        const QString b = controller().addNode(QStringLiteral("math.random"), 0, 100);
        controller().setSelection({a, b});
        const QVariantMap form = controller().form();
        QVERIFY(!form.value(QStringLiteral("oneType")).toBool());
        QVERIFY(form.value(QStringLiteral("fields")).toList().isEmpty());
        QVERIFY(!controller().setSelectedField(QStringLiteral("fade_in"), 10));
    }

    void theNodeSummaryShowsItsCodeAsCodeAndReadsWithoutBackticks()
    {
        const bool wasActive = QAccessible::isActive();
        QAccessible::setActive(true);
        auto restore = qScopeGuard([&] { QAccessible::setActive(wasActive); });
        controller().setSelection({controller().addNode(QStringLiteral("tags.transform"), 0, 0)});
        showPanel();
        QQuickItem *summary = item(QStringLiteral("nodeInspectorSummary"));
        QVERIFY(summary);
        QTRY_VERIFY(summary->isVisible());
        const QString shown = summary->property("text").toString();
        QVERIFY2(!shown.contains(u'`'), qPrintable(shown));
        QCOMPARE(shown.count(QStringLiteral("background-color")), 2);
        QAccessibleInterface *read = QAccessible::queryAccessibleInterface(summary);
        QVERIFY(read);
        QCOMPARE(read->text(QAccessible::Name), QStringLiteral("\\t over tags after before; t1 and t2 when timed, accel when it is not 1."));
    }

    void aWiredFieldNamesItsSource()
    {
        const QString number = controller().addNode(QStringLiteral("values.number"), 0, 0);
        const QString random = controller().addNode(QStringLiteral("math.random"), 200, 0);
        QVERIFY(controller().connectPorts(number, QStringLiteral("value"), random, QStringLiteral("max")).isEmpty());
        controller().setSelection({random});
        const QVariantMap max = formField(controller(), QStringLiteral("max"));
        QCOMPARE(max.value(QStringLiteral("from")).toString(), QStringLiteral("%1 › value").arg(number));
        QCOMPARE(max.value(QStringLiteral("fromNode")).toString(), number);
        QVERIFY(formField(controller(), QStringLiteral("min")).value(QStringLiteral("from")).toString().isEmpty());
    }

    void aPointIsPickedOnTheVideoOnce()
    {
        const QString tag = controller().addNode(QStringLiteral("tags.tag"), 0, 0);
        controller().setSelection({tag});
        QVERIFY(controller().setSelectedField(QStringLiteral("tag"), QStringLiteral("pos")));
        controller().pickPoint(QStringLiteral("value"));
        QVERIFY(controller().pickingPoint().isEmpty());
        controller().pickPoint(QStringLiteral("point"));
        QCOMPARE(controller().pickingPoint(), QStringLiteral("point"));
        const std::size_t before = m_session->historySize();
        QVERIFY(controller().pointPicked(640, 360));
        QVERIFY(controller().pickingPoint().isEmpty());
        QCOMPARE(stored(controller(), tag, QStringLiteral("point")).toList(), (QVariantList{640.0, 360.0}));
        QCOMPARE(m_session->historySize(), before + 1);
        QVERIFY(!controller().pointPicked(1, 2));
    }

    void aRefusedNodeNameSaysWhy()
    {
        const QString a = controller().addNode(QStringLiteral("tags.fade"), 0, 0);
        const QString b = controller().addNode(QStringLiteral("tags.fade"), 0, 100);
        QCOMPARE(controller().nodeNameRefusal(b, a), QStringLiteral("Another node is called “%1”.").arg(a));
        QCOMPARE(controller().nodeNameRefusal(b, QStringLiteral("a b")), QStringLiteral("Use only letters, digits, _ and -"));
        QCOMPARE(controller().nodeNameRefusal(b, QString()), QStringLiteral("Enter a name"));
        QVERIFY(controller().nodeNameRefusal(b, QStringLiteral("pop")).isEmpty());
    }

    void thePanelScrubsStepsAndRefusesTypedValues()
    {
        const QString random = controller().addNode(QStringLiteral("math.random"), 0, 0);
        controller().setSelection({random});
        showPanel();
        QQuickItem *field = item(QStringLiteral("nodeFieldValue_step"));
        QVERIFY(field);
        QCOMPARE(field->height(), 24.0);

        QQuickItem *up = item(QStringLiteral("nodeFieldValue_stepUp"));
        QVERIFY(up);
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, up->mapToScene(QPointF(up->width() / 2, up->height() / 2)).toPoint());
        QTRY_COMPARE(stored(controller(), random, QStringLiteral("step")).toDouble(), 1.0);
        QTRY_VERIFY(item(QStringLiteral("nodeField_stepReset"))->isVisible());
        QCOMPARE(field->property("stateText").toString(), QStringLiteral("Changed from the default"));

        QQuickItem *drag = item(QStringLiteral("nodeFieldValue_stepDrag"));
        const QPoint at = drag->mapToScene(QPointF(drag->width() / 2, drag->height() / 2)).toPoint();
        QTest::mousePress(m_view.get(), Qt::LeftButton, {}, at);
        for (int dx = 4; dx <= 40; dx += 4)
            QTest::mouseMove(m_view.get(), at + QPoint(dx, 0));
        QTest::mouseRelease(m_view.get(), Qt::LeftButton, {}, at + QPoint(40, 0));
        QTRY_COMPARE(stored(controller(), random, QStringLiteral("step")).toDouble(), 11.0);

        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, at);
        QQuickItem *input = item(QStringLiteral("nodeFieldValue_stepInput"));
        QTRY_VERIFY(input->hasActiveFocus());
        QTest::keyClick(m_view.get(), Qt::Key_A, Qt::ControlModifier);
        QTest::keyClick(m_view.get(), '-');
        QTest::keyClick(m_view.get(), '3');
        QTest::keyClick(m_view.get(), Qt::Key_Return);
        QTRY_VERIFY(item(QStringLiteral("nodeField_stepRefusal"))->isVisible());
        QCOMPARE(item(QStringLiteral("nodeField_stepRefusal"))->property("text").toString(), QStringLiteral("At least 0"));
        QVERIFY(!item(QStringLiteral("nodeField_stepRange"))->isVisible());
        QCOMPARE(stored(controller(), random, QStringLiteral("step")).toDouble(), 11.0);

        QQuickItem *reset = item(QStringLiteral("nodeField_stepReset"));
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, reset->mapToScene(QPointF(reset->width() / 2, reset->height() / 2)).toPoint());
        QTRY_COMPARE(stored(controller(), random, QStringLiteral("step")).toDouble(), 0.0);
        QTRY_VERIFY(!item(QStringLiteral("nodeField_stepRefusal"))->isVisible());
    }

    void noFieldLabelIsCutOff()
    {
        for (const char *type : {"math.random", "tags.fade"}) {
            const QString node = controller().addNode(QString::fromLatin1(type), 0, 0);
            controller().setSelection({node});
            showPanel();
            for (const QVariant &f : controller().form().value(QStringLiteral("fields")).toList()) {
                const QString name = f.toMap().value(QStringLiteral("name")).toString();
                QQuickItem *label = item(QStringLiteral("nodeField_%1Label").arg(name));
                QVERIFY2(label, qPrintable(name));
                QVERIFY2(!label->property("truncated").toBool(), qPrintable(QStringLiteral("%1: %2").arg(QLatin1String(type), name)));
                QQuickItem *segments = item(QStringLiteral("nodeFieldChoice_%1").arg(name));
                if (segments && segments->property("choices").isValid())
                    QVERIFY2(segments->width() >= segments->implicitWidth(), qPrintable(QStringLiteral("%1: %2").arg(QLatin1String(type), name)));
            }
        }
    }

    void everyFieldOfANodeEndsAtTheSameX()
    {
        const QString random = controller().addNode(QStringLiteral("math.random"), 0, 0);
        controller().setSelection({random});
        showPanel();
        QVERIFY(item(QStringLiteral("nodeField_stepRange"))->isVisible());
        QVERIFY(!item(QStringLiteral("nodeField_minRange"))->isVisible());
        const auto rightEdge = [this](const QString &name) {
            QQuickItem *field = item(name);
            return field ? field->mapToScene(QPointF(field->width(), 0)).x() : -1.0;
        };
        const qreal edge = rightEdge(QStringLiteral("nodeFieldValue_min"));
        QVERIFY(edge > 0);
        QCOMPARE(rightEdge(QStringLiteral("nodeFieldValue_max")), edge);
        QCOMPARE(rightEdge(QStringLiteral("nodeFieldValue_step")), edge);
        QCOMPARE(rightEdge(QStringLiteral("nodeFieldValue_seed")), edge);
    }

    void thePanelSaysMixedForSeveralNodes()
    {
        const QString a = controller().addNode(QStringLiteral("tags.fade"), 0, 0);
        const QString b = controller().addNode(QStringLiteral("tags.fade"), 0, 100);
        controller().setSelection({a});
        QVERIFY(controller().setSelectedField(QStringLiteral("fade_in"), 150));
        controller().setSelection({a, b});
        showPanel();
        QCOMPARE(item(QStringLiteral("nodeInspectorTitle"))->property("text").toString(), QStringLiteral("2 Fade nodes"));
        QCOMPARE(item(QStringLiteral("nodeFieldValue_fade_inInput"))->property("text").toString(), QStringLiteral("Mixed"));
        QVERIFY(item(QStringLiteral("nodeSelectionGroup"))->isVisible());
        QVERIFY(item(QStringLiteral("nodeSelectionDelete"))->isVisible());
        QVERIFY(!item(QStringLiteral("nodeInspectorValuesTitle"))->isVisible());
    }

    void aValueFromZeroToOneIsASliderWithItsNumber()
    {
        application::PluginNode plugin{"example.mix", "Mix", "Mix", "return {}", {}};
        plugin.spec.id = application::pluginNodeType("example.mix", "mix");
        plugin.spec.category = "example.mix";
        application::FieldSpec amount{"amount", application::FieldKind::Number, json::Json(0.5), "How much."};
        amount.minimum = 0;
        amount.maximum = 1;
        plugin.spec.fields.push_back(amount);
        application::setPluginNodes({plugin}, {});
        const QString mix = controller().addNode(QString::fromStdString(plugin.spec.id), 0, 0);
        QVERIFY(!mix.isEmpty());
        controller().setSelection({mix});
        QCOMPARE(controller().fieldRefusal(QStringLiteral("amount"), 1.5), QStringLiteral("Between 0 and 1"));
        showPanel();
        QQuickItem *slider = item(QStringLiteral("nodeFieldSlider_amount"));
        QVERIFY(slider);
        QVERIFY(item(QStringLiteral("nodeFieldValue_amount")));
        QCOMPARE(slider->height(), 24.0);
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, slider->mapToScene(QPointF(slider->width() - 2, slider->height() / 2)).toPoint());
        QTRY_VERIFY(stored(controller(), mix, QStringLiteral("amount")).toDouble() > 0.9);
    }

    void smallChoicesAreSegmented()
    {
        const QString particles = controller().addNode(QStringLiteral("units.particles"), 0, 0);
        controller().setSelection({particles});
        showPanel();
        QQuickItem *ellipse = item(QStringLiteral("nodeFieldChoice_area_ellipse"));
        QVERIFY(ellipse);
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, ellipse->mapToScene(QPointF(ellipse->width() / 2, ellipse->height() / 2)).toPoint());
        QTRY_COMPARE(stored(controller(), particles, QStringLiteral("area")).toString(), QStringLiteral("ellipse"));
    }

    void smallChoicesTooWideForThePanelAreAList()
    {
        const QString random = controller().addNode(QStringLiteral("math.random"), 0, 0);
        controller().setSelection({random});
        showPanel();
        m_view->resize(200, 640);
        QTRY_VERIFY(!item(QStringLiteral("nodeFieldChoice_scope_line")));
        QQuickItem *list = item(QStringLiteral("nodeFieldChoice_scope"));
        QVERIFY(list);
        QVERIFY(!list->property("choices").isValid());
        QVERIFY(!item(QStringLiteral("nodeField_scopeLabel"))->property("truncated").toBool());
    }

    void noOnLineOrOutputsLabelIsCutOffAndLongNamesGetATooltip()
    {
        QVERIFY(controller().addPreset(0));
        const QString calc = controller().addNode(QStringLiteral("math.calculate"), 0, 0);
        QVERIFY(!calc.isEmpty());
        QVERIFY(controller().connectPorts(calc, QStringLiteral("result"), QStringLiteral("emit"), QStringLiteral("layer")).isEmpty());
        QTRY_VERIFY(!controller().previewLines().isEmpty());
        controller().setSelection({calc});
        showPanel();
        QQuickItem *valuePort = item(QStringLiteral("nodeValuePort_result"));
        QQuickItem *outputName = item(QStringLiteral("nodeOutputName_result"));
        QVERIFY(valuePort);
        QVERIFY(outputName);
        QVERIFY(!valuePort->property("truncated").toBool());
        QVERIFY(!outputName->property("truncated").toBool());

        application::PluginNode plugin{"example.longport", "LongPort", "LongPort", "return {}", {}};
        plugin.spec.id = application::pluginNodeType("example.longport", "longport");
        plugin.spec.category = "example.longport";
        plugin.spec.outputs.push_back({"very_long_output_port_name_that_exceeds_the_cap", application::PortType::Number});
        application::setPluginNodes({plugin}, {});
        const QString longNode = controller().addNode(QString::fromStdString(plugin.spec.id), 100, 0);
        QVERIFY(!longNode.isEmpty());
        controller().setSelection({longNode});
        QTRY_VERIFY(item(QStringLiteral("nodeOutputName_very_long_output_port_name_that_exceeds_the_cap")));
        QQuickItem *longOut = item(QStringLiteral("nodeOutputName_very_long_output_port_name_that_exceeds_the_cap"));
        QVERIFY(longOut->property("truncated").toBool());
        QVERIFY(m_view->rootObject()->property("labelWidth").toReal() <= 125.0);
        QCOMPARE(longOut->property("text").toString(), QStringLiteral("very_long_output_port_name_that_exceeds_the_cap"));
    }

    void scopeChoicesShowTheirTitlesAsAList()
    {
        const QStringList expected{QStringLiteral("The graph\u2019s seed"), QStringLiteral("Each line"),
                                   QStringLiteral("Each unit"), QStringLiteral("Each piece")};
        for (const char *type : {"math.random", "units.particles", "output.build"}) {
            const QString node = controller().addNode(QString::fromLatin1(type), 0, 0);
            controller().setSelection({node});
            showPanel();
            QTRY_VERIFY(!item(QStringLiteral("nodeFieldChoice_scope_line")));
            QQuickItem *list = item(QStringLiteral("nodeFieldChoice_scope"));
            QVERIFY(list);
            QCOMPARE(list->property("model").toStringList(), expected);
            QCOMPARE(list->property("currentText").toString(), QStringLiteral("Each piece"));
            QVERIFY(QMetaObject::invokeMethod(list, "activated", Q_ARG(int, 0)));
            QTRY_COMPARE(stored(controller(), node, QStringLiteral("scope")).toString(), QStringLiteral("graph"));
            QTRY_COMPARE(list->property("currentText").toString(), QStringLiteral("The graph\u2019s seed"));
            QVERIFY(!item(QStringLiteral("nodeField_scopeLabel"))->property("truncated").toBool());
            QQuickItem *seedRow = item(QStringLiteral("nodeField_seed"));
            QVERIFY(seedRow);
            QQuickItem *newSeed = seedRow->findChild<QQuickItem *>(QStringLiteral("nodeNewSeed"));
            QVERIFY(newSeed && newSeed->isVisible());
        }
    }

    void tagShowsOnlyTheChosenTagsEditorWithItsUnitAndRange()
    {
        const QString tag = controller().addNode(QStringLiteral("tags.tag"), 0, 0);
        controller().setSelection({tag});
        const auto fieldNames = [&] {
            QStringList out;
            for (const QVariant &f : controller().form().value(QStringLiteral("fields")).toList())
                out << f.toMap().value(QStringLiteral("name")).toString();
            return out;
        };
        QCOMPARE(fieldNames(), (QStringList{QStringLiteral("tag"), QStringLiteral("value")}));
        QVERIFY(formField(controller(), QStringLiteral("tag")).value(QStringLiteral("mono")).toBool());
        QCOMPARE(formField(controller(), QStringLiteral("value")).value(QStringLiteral("range")).toString(), QStringLiteral("1 – 9"));
        QCOMPARE(controller().fieldRefusal(QStringLiteral("value"), 10), QStringLiteral("Between 1 and 9"));
        QCOMPARE(controller().fieldRefusal(QStringLiteral("value"), 1.5), QStringLiteral("Enter a whole number"));

        QVERIFY(controller().setSelectedField(QStringLiteral("tag"), QStringLiteral("fscx")));
        QCOMPARE(formField(controller(), QStringLiteral("value")).value(QStringLiteral("unit")).toString(), QStringLiteral("%"));
        QCOMPARE(formField(controller(), QStringLiteral("value")).value(QStringLiteral("range")).toString(), QStringLiteral("At least 0"));

        QVERIFY(controller().setSelectedField(QStringLiteral("tag"), QStringLiteral("fr")));
        QCOMPARE(formField(controller(), QStringLiteral("value")).value(QStringLiteral("unit")).toString(), QStringLiteral("°"));

        QVERIFY(controller().setSelectedField(QStringLiteral("tag"), QStringLiteral("c")));
        QCOMPARE(fieldNames(), (QStringList{QStringLiteral("tag"), QStringLiteral("colour")}));

        QVERIFY(controller().setSelectedField(QStringLiteral("tag"), QStringLiteral("clip")));
        QCOMPARE(fieldNames(), (QStringList{QStringLiteral("tag"), QStringLiteral("point"), QStringLiteral("point2"), QStringLiteral("drawing")}));
        QVERIFY(formField(controller(), QStringLiteral("drawing")).value(QStringLiteral("mono")).toBool());

        QVERIFY(controller().setSelectedField(QStringLiteral("tag"), QStringLiteral("fn")));
        QCOMPARE(fieldNames(), (QStringList{QStringLiteral("tag"), QStringLiteral("text")}));
        QCOMPARE(formField(controller(), QStringLiteral("text")).value(QStringLiteral("kind")).toString(), QStringLiteral("Font"));

        QVERIFY(controller().setSelectedField(QStringLiteral("tag"), QStringLiteral("r")));
        QCOMPARE(formField(controller(), QStringLiteral("text")).value(QStringLiteral("kind")).toString(), QStringLiteral("Style"));
        QVERIFY(!formField(controller(), QStringLiteral("text")).value(QStringLiteral("choices")).toStringList().isEmpty());

        QVERIFY(controller().setSelectedField(QStringLiteral("tag"), QStringLiteral("fade")));
        QCOMPARE(fieldNames(), (QStringList{QStringLiteral("tag"), QStringLiteral("fade")}));
        QCOMPARE(formField(controller(), QStringLiteral("fade")).value(QStringLiteral("kind")).toString(), QStringLiteral("Fade7"));
        showPanel();
        QVERIFY(item(QStringLiteral("nodeFieldFade_a1")));
        QVERIFY(item(QStringLiteral("nodeFieldFade_t4")));

        const QString shape = controller().addNode(QStringLiteral("drawings.shape"), 100, 0);
        controller().setSelection({shape});
        QVERIFY(formField(controller(), QStringLiteral("shape")).value(QStringLiteral("mono")).toBool());
    }

    void severalTagsAddsRowsTogglesInputPortsAndWires()
    {
        const QString num = controller().addNode(QStringLiteral("values.number"), 0, 0);
        const QString many = controller().addNode(QStringLiteral("tags.tags"), 200, 0);
        controller().setSelection({many});
        showPanel();
        QQuickItem *add = item(QStringLiteral("nodeTagListAdd"));
        QVERIFY(add);
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, add->mapToScene(QPointF(add->width() / 2, add->height() / 2)).toPoint());
        QTRY_COMPARE(formField(controller(), QStringLiteral("tags")).value(QStringLiteral("rows")).toList().size(), 1);
        QQuickItem *showInput = item(QStringLiteral("nodeTagRowInput_0"));
        QVERIFY(showInput);
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, showInput->mapToScene(QPointF(showInput->width() / 2, showInput->height() / 2)).toPoint());
        QTRY_VERIFY(formField(controller(), QStringLiteral("tags")).value(QStringLiteral("rows")).toList().front().toMap().value(QStringLiteral("input")).toBool());
        QTRY_VERIFY(showInput->property("checked").toBool());

        QVERIFY(controller().connectPorts(num, QStringLiteral("value"), many, QStringLiteral("frz")).isEmpty());
        QTRY_VERIFY(item(QStringLiteral("nodeTagRowChip_0")));

        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, showInput->mapToScene(QPointF(showInput->width() / 2, showInput->height() / 2)).toPoint());
        QTRY_VERIFY(!item(QStringLiteral("nodeTagRowChip_0")));
        const bool wiredToMany = std::ranges::any_of(controller().wires(), [&](const QVariant &w) {
            return w.toMap().value(QStringLiteral("toNode")).toString() == many;
        });
        QVERIFY(!wiredToMany);

        QQuickItem *remove = item(QStringLiteral("nodeTagRowRemove_0"));
        QVERIFY(remove);
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, remove->mapToScene(QPointF(remove->width() / 2, remove->height() / 2)).toPoint());
        QTRY_COMPARE(formField(controller(), QStringLiteral("tags")).value(QStringLiteral("rows")).toList().size(), 0);
    }

    void severalTagsTakesRowsFromAJavaScriptArray()
    {
        const QString many = controller().addNode(QStringLiteral("tags.tags"), 0, 0);
        controller().setSelection({many});
        QJSEngine js;
        const QJSValue rows = js.evaluate(QStringLiteral("[{ tag: 'frz', value: 30, input: false }]"));
        QVERIFY(rows.isArray());
        QVERIFY(controller().setSelectedField(QStringLiteral("tags"), QVariant::fromValue(rows)));
        const QVariantList shown = formField(controller(), QStringLiteral("tags")).value(QStringLiteral("rows")).toList();
        QCOMPARE(shown.size(), 1);
        QCOMPARE(shown.front().toMap().value(QStringLiteral("tag")).toString(), QStringLiteral("frz"));
    }

    void movePiecesShowsPathFieldsRefusesBadPathAndShowsLuaErrorAboveTrustLine()
    {
        struct SyntaxCheckLua : application::LuaNodePort {
            std::expected<std::vector<std::vector<application::NodeValue>>, Failure> run(const Call &call) override
            {
                if (call.code.find("u.x +") != std::string::npos && call.code.find("u.x + 1") == std::string::npos)
                    return std::unexpected(Failure{"code:1: unexpected symbol near '<eof>'", false});
                return std::vector<std::vector<application::NodeValue>>{};
            }
        };
        ui::TemplateEditorController editor;
        editor.setSessionSource([this] { return &*m_session; });
        controller().shareTrustWith(&editor);
        SyntaxCheckLua lua;
        controller().setLuaNodes([&] { return &lua; });

        const QString mv = controller().addNode(QStringLiteral("tags.move"), 0, 0);
        controller().setSelection({mv});
        QVERIFY(!formField(controller(), QStringLiteral("from")).isEmpty());
        QVERIFY(formField(controller(), QStringLiteral("path")).isEmpty());

        QVERIFY(controller().setSelectedField(QStringLiteral("mode"), QStringLiteral("pieces")));
        QVERIFY(formField(controller(), QStringLiteral("from")).isEmpty());
        QVERIFY(formField(controller(), QStringLiteral("to")).isEmpty());
        const QVariantMap pathRow = formField(controller(), QStringLiteral("path"));
        QVERIFY(!pathRow.isEmpty());
        QVERIFY(!pathRow.value(QStringLiteral("placeholder")).toString().isEmpty());
        QCOMPARE(controller().fieldRefusal(QStringLiteral("path"), QStringLiteral("10, 20")),
                 QStringLiteral("Enter at least two points as x1, y1, x2, y2…"));
        QVERIFY(controller().fieldRefusal(QStringLiteral("path"), QStringLiteral("10, 20, 30, 40")).isEmpty());

        const QVariantMap exprRow = formField(controller(), QStringLiteral("path_expression"));
        QVERIFY(exprRow.value(QStringLiteral("code")).toBool());
        QCOMPARE(exprRow.value(QStringLiteral("placeholder")).toString(), QStringLiteral("Lua, e.g. u.x + t * 80, u.y"));
        QVERIFY(controller().setSelectedField(QStringLiteral("path_expression"), QStringLiteral("u.x +")));
        QVERIFY(controller().hasLua());
        QVERIFY(!controller().trusted());

        showPanel();
        QQuickItem *codeArea = item(QStringLiteral("nodeLuaCode"));
        QVERIFY(codeArea);
        QVERIFY(codeArea->isEnabled());
        QQuickItem *refusal = item(QStringLiteral("nodeField_path_expressionRefusal"));
        QQuickItem *trust = item(QStringLiteral("nodeField_path_expressionTrust"));
        QVERIFY(refusal && trust);
        QTRY_VERIFY(refusal->isVisible());
        QTRY_VERIFY(trust->isVisible());
        QVERIFY(refusal->property("text").toString().startsWith(QStringLiteral("Path expression:1:")));
        QCOMPARE(trust->property("text").toString(),
                 QStringLiteral("Nothing runs until you trust the file’s Lua: choose Preview in the notice above."));
        QVERIFY(trust->mapToScene(QPointF(0, 0)).y() > refusal->mapToScene(QPointF(0, 0)).y());

        for (const QVariant &f : controller().form().value(QStringLiteral("fields")).toList()) {
            const QString name = f.toMap().value(QStringLiteral("name")).toString();
            QQuickItem *label = item(QStringLiteral("nodeField_%1Label").arg(name));
            QVERIFY2(label, qPrintable(name));
            QVERIFY2(!label->property("truncated").toBool(), qPrintable(name));
        }
    }

    void tagEditorScreenshots()
    {
        const QString out = qEnvironmentVariable("HIKARI_TAG_SHOT_DIR");
        if (out.isEmpty())
            QSKIP("HIKARI_TAG_SHOT_DIR is not set");
        QVERIFY(QDir().mkpath(out));
        ui::SettingsStore settings;
        settings.setValue(QStringLiteral("appearance.followSystem"), false);
        settings.setValue(QStringLiteral("appearance.theme"), QStringLiteral("light"));
        ui::theme::useSettings(&settings);
        auto restore = qScopeGuard([] {
            ui::theme::useSettings(nullptr);
            QGuiApplication::setPalette(QPalette());
        });

        const QString num = controller().addNode(QStringLiteral("values.number"), 0, 0);
        const QString tag = controller().addNode(QStringLiteral("tags.tag"), 0, 100);
        const QString many = controller().addNode(QStringLiteral("tags.tags"), 200, 100);
        controller().setSelection({many});
        const QVariantList rows{
            QVariantMap{{QStringLiteral("tag"), QStringLiteral("frz")}, {QStringLiteral("value"), 15.0}, {QStringLiteral("input"), true}},
            QVariantMap{{QStringLiteral("tag"), QStringLiteral("1c")}, {QStringLiteral("value"), QStringLiteral("#40A0FF")}, {QStringLiteral("input"), false}},
            QVariantMap{{QStringLiteral("tag"), QStringLiteral("pos")}, {QStringLiteral("value"), QVariantList{640.0, 360.0}}, {QStringLiteral("input"), false}},
            QVariantMap{{QStringLiteral("tag"), QStringLiteral("fn")}, {QStringLiteral("value"), QStringLiteral("Sans")}, {QStringLiteral("input"), false}},
        };
        QVERIFY(controller().setSelectedField(QStringLiteral("tags"), rows));
        QVERIFY(controller().connectPorts(num, QStringLiteral("value"), many, QStringLiteral("frz")).isEmpty());

        showPanel();
        const auto grab = [&](const QString &name) {
            QTest::qWait(150);
            QVERIFY(m_view->grabWindow().save(out + QLatin1Char('/') + name + QStringLiteral(".png")));
        };
        for (const auto &[label, themeId] : {std::pair{QStringLiteral("light"), QStringLiteral("light")},
                                             std::pair{QStringLiteral("dark"), QStringLiteral("dark")},
                                             std::pair{QStringLiteral("hc-black"), QStringLiteral("highContrastBlack")}}) {
            settings.setValue(QStringLiteral("appearance.theme"), themeId);
            m_view->setColor(ui::theme::current().roles.panel);
            QTest::qWait(150);
            controller().setSelection({tag});
            QVERIFY(controller().setSelectedField(QStringLiteral("tag"), QStringLiteral("frz")));
            QVERIFY(controller().setSelectedField(QStringLiteral("value"), 15.0));
            grab(label + QStringLiteral("-tag-frz"));
            QVERIFY(controller().setSelectedField(QStringLiteral("tag"), QStringLiteral("clip")));
            QVERIFY(controller().setSelectedField(QStringLiteral("drawing"), QStringLiteral("m 0 0 l 120 0 120 40 0 40")));
            grab(label + QStringLiteral("-tag-clip"));
            QVERIFY(controller().setSelectedField(QStringLiteral("tag"), QStringLiteral("fade")));
            grab(label + QStringLiteral("-tag-fade"));
            QVERIFY(controller().setSelectedField(QStringLiteral("tag"), QStringLiteral("fn")));
            QVERIFY(controller().setSelectedField(QStringLiteral("text"), QStringLiteral("Sans")));
            grab(label + QStringLiteral("-tag-fn"));
            controller().setSelection({many});
            grab(label + QStringLiteral("-tags-several"));
        }
    }

    void audioPeaksShowsAnchorAndVideoFrameHint()
    {
        const QString peaks = controller().addNode(QStringLiteral("audio.peaks"), 0, 0);
        controller().setSelection({peaks});
        showPanel();
        QQuickItem *combo = item(QStringLiteral("nodeFieldChoice_anchor"));
        QVERIFY(combo);
        QCOMPARE(combo->property("model").toStringList(),
                 (QStringList{QStringLiteral("Span"), QStringLiteral("Start"), QStringLiteral("Middle"), QStringLiteral("End")}));
        QCOMPARE(combo->property("currentText").toString(), QStringLiteral("Span"));

        m_view->resize(420, 640);
        QTRY_VERIFY(item(QStringLiteral("nodeFieldChoice_anchor_middle")) != nullptr);
        QQuickItem *middle = item(QStringLiteral("nodeFieldChoice_anchor_middle"));
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, middle->mapToScene(QPointF(middle->width() / 2, middle->height() / 2)).toPoint());
        QTRY_COMPARE(stored(controller(), peaks, QStringLiteral("anchor")).toString(), QStringLiteral("middle"));
        QCOMPARE(item(QStringLiteral("nodeField_smoothingRange"))->property("text").toString(), QStringLiteral("At least 0"));

        double fps = 25.0;
        controller().setVideoFps([&] { return fps; });
        QVERIFY(controller().setSelectedField(QStringLiteral("smoothing"), 80));
        QTRY_COMPARE(item(QStringLiteral("nodeField_smoothingRange"))->property("text").toString(), QStringLiteral("≈ 2 frame(s)"));
        QVERIFY(controller().setSelectedField(QStringLiteral("smoothing"), 40));
        QTRY_COMPARE(item(QStringLiteral("nodeField_smoothingRange"))->property("text").toString(), QStringLiteral("≈ 1 frame(s)"));
        fps = 0.0;
        controller().videoFpsChanged();
        QTRY_COMPARE(item(QStringLiteral("nodeField_smoothingRange"))->property("text").toString(), QStringLiteral("At least 0"));
        controller().setVideoFps({});
    }

    void relativePlacementShowsRotationAndScaleOnlyWhenChecked()
    {
        for (const char *type : {"units.array", "tags.move"}) {
            const QString node = controller().addNode(QString::fromLatin1(type), 0, 0);
            controller().setSelection({node});
            showPanel();
            QVERIFY(!item(QStringLiteral("nodeField_rotation")));
            QVERIFY(!item(QStringLiteral("nodeField_scale")));
            QQuickItem *check = item(QStringLiteral("nodeFieldBool_relative"));
            QVERIFY(check);
            QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, check->mapToScene(QPointF(check->width() / 2, check->height() / 2)).toPoint());
            QTRY_VERIFY(item(QStringLiteral("nodeField_rotation")) != nullptr);
            QTRY_VERIFY(item(QStringLiteral("nodeField_scale")) != nullptr);
            const QVariantList fields = controller().form().value(QStringLiteral("fields")).toList();
            QStringList names;
            for (const QVariant &f : fields)
                names << f.toMap().value(QStringLiteral("name")).toString();
            const qsizetype relIndex = names.indexOf(QStringLiteral("relative"));
            QVERIFY(relIndex >= 0);
            QCOMPARE(names.value(relIndex + 1), QStringLiteral("rotation"));
            QCOMPARE(names.value(relIndex + 2), QStringLiteral("scale"));
        }
    }

    void problemsPillUsesWorstSeverityAndBlocksOnlyOnError()
    {
        const auto presets = controller().presets();
        const auto pulse = std::ranges::find_if(presets, [](const QVariant &p) {
            return p.toMap().value(QStringLiteral("title")).toString() == QStringLiteral("Audio pulse");
        });
        QVERIFY(pulse != presets.end());
        QVERIFY(controller().addPreset(pulse->toMap().value(QStringLiteral("index")).toInt()));

        m_view = std::make_unique<QQuickView>();
        QQmlComponent component(m_view->engine());
        component.setData(R"qml(
            import QtQuick
            import Hikari.Ui
            Item {
                required property NodeEffectsController controller
                width: 1100
                height: 600
                MessageHost { id: host }
                NodeModeBar { anchors.left: parent.left; anchors.right: parent.right; controller: parent.controller; messages: host }
            }
        )qml", QUrl(QStringLiteral("qrc:/test/NodeModeBarHost.qml")));
        QVERIFY2(component.isReady(), qPrintable(component.errorString()));
        std::unique_ptr<QObject> host(component.createWithInitialProperties(
            {{QStringLiteral("controller"), QVariant::fromValue(m_controller.get())}}));
        QVERIFY(host);
        auto *rootItem = qobject_cast<QQuickItem *>(host.get());
        QVERIFY(rootItem);
        rootItem->setParentItem(m_view->contentItem());
        m_view->resize(1100, 600);
        m_view->show();
        QVERIFY(QTest::qWaitForWindowExposed(m_view.get()));
        const auto find = [&](const QString &name) { return named(m_view->contentItem(), name); };
        auto *theme = m_view->engine()->singletonInstance<ui::Theme *>("Hikari.Ui", "Theme");
        QVERIFY(theme);

        QTRY_COMPARE(controller().problems().size(), 1);
        QTRY_COMPARE(find(QStringLiteral("nodeProblemsText"))->property("text").toString(), QStringLiteral("1 problem"));
        QCOMPARE(find(QStringLiteral("nodeProblemsText"))->property("color").value<QColor>(), theme->warning());
        QVERIFY(find(QStringLiteral("nodeApply"))->isEnabled());
        QVERIFY(QMetaObject::invokeMethod(find(QStringLiteral("nodeProblems")), "clicked"));
        auto *popup = host->findChild<QObject *>(QStringLiteral("nodeProblemsPopup"));
        QVERIFY(popup);
        QTRY_VERIFY(popup->property("visible").toBool());
        auto *popupContent = popup->property("contentItem").value<QQuickItem *>();
        QQuickItem *heading = named(popupContent, QStringLiteral("nodeProblemsHeading"));
        QVERIFY(heading);
        QVERIFY(heading->property("text").toString().startsWith(QStringLiteral("1 problem")));
        QVERIFY(!heading->property("text").toString().contains(QStringLiteral("Apply waits")));

        const QString bad = controller().addNode(QStringLiteral("math.calculate"), 0, 0);
        QVERIFY(!bad.isEmpty());
        controller().setField(bad, QStringLiteral("op"), QStringLiteral("square_root"));
        controller().setField(bad, QStringLiteral("a"), -1.0);
        QCOMPARE(controller().connectPorts(bad, QStringLiteral("result"), QStringLiteral("grow"), QStringLiteral("b")), QString());
        QTRY_COMPARE(controller().problems().size(), 2);
        QTRY_COMPARE(find(QStringLiteral("nodeProblemsText"))->property("text").toString(), QStringLiteral("2 problems"));
        QCOMPARE(find(QStringLiteral("nodeProblemsText"))->property("color").value<QColor>(), theme->danger());
        QTRY_VERIFY(!find(QStringLiteral("nodeApply"))->isEnabled());
        QTRY_VERIFY(heading->property("text").toString().startsWith(QStringLiteral("2 problem")));
        QVERIFY(heading->property("text").toString().endsWith(QStringLiteral(" · Apply waits until they’re fixed")));
        host.reset();
    }

    void forEachShowsKeepTagsAndSourceTagsListsItsOutputs()
    {
        const QString fe = controller().addNode(QStringLiteral("units.for_each"), 0, 0);
        controller().setSelection({fe});
        showPanel();
        QCOMPARE(stored(controller(), fe, QStringLiteral("keep_tags")).toBool(), false);
        QQuickItem *check = item(QStringLiteral("nodeFieldBool_keep_tags"));
        QVERIFY(check);
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {},
                          check->mapToScene(QPointF(check->width() / 2, check->height() / 2)).toPoint());
        QTRY_COMPARE(stored(controller(), fe, QStringLiteral("keep_tags")).toBool(), true);

        const QString src = controller().addNode(QStringLiteral("units.source_tags"), 0, 200);
        controller().setSelection({src});
        const QVariantMap insp = controller().inspector();
        QVERIFY(insp.value(QStringLiteral("fields")).toList().isEmpty());
        QStringList outputs;
        for (const QVariant &o : insp.value(QStringLiteral("outputs")).toList())
            outputs << o.toMap().value(QStringLiteral("name")).toString();
        QCOMPARE(outputs,
                 (QStringList{QStringLiteral("position"), QStringLiteral("origin"), QStringLiteral("primary"),
                              QStringLiteral("secondary"), QStringLiteral("outline"), QStringLiteral("back"),
                              QStringLiteral("primary_alpha"), QStringLiteral("secondary_alpha"),
                              QStringLiteral("outline_alpha"), QStringLiteral("back_alpha"), QStringLiteral("size"),
                              QStringLiteral("scale_x"), QStringLiteral("scale_y"), QStringLiteral("rotation"),
                              QStringLiteral("alignment"), QStringLiteral("has_position")}));
    }

    void buildExportShowsDismissibleNoticeInModeBar()
    {
        QTranslator en;
        const bool loadedEn = en.load(QStringLiteral("hikarisub_en"), QStringLiteral(QT_TESTCASE_BUILDDIR "/../../i18n/qm"));
        if (loadedEn)
            QCoreApplication::installTranslator(&en);
        auto removeEn = qScopeGuard([&] {
            if (loadedEn)
                QCoreApplication::removeTranslator(&en);
        });

        const QString build = controller().addNode(QStringLiteral("output.build"), 220, 0);
        QCOMPARE(controller().connectPorts(QStringLiteral("syl"), QStringLiteral("units"), build, QStringLiteral("units")), QString());
        QCOMPARE(controller().connectPorts(build, QStringLiteral("units"), QStringLiteral("emit"), QStringLiteral("units")), QString());

        m_view = std::make_unique<QQuickView>();
        QQmlComponent component(m_view->engine());
        component.setData(R"qml(
            import QtQuick
            import Hikari.Ui
            Rectangle {
                required property NodeEffectsController controller
                width: 1100
                height: 140
                color: Theme.background
                MessageHost { id: host }
                NodeModeBar { anchors.left: parent.left; anchors.right: parent.right; controller: parent.controller; messages: host }
            }
        )qml", QUrl(QStringLiteral("qrc:/test/NodeModeBarNoticeHost.qml")));
        QVERIFY2(component.isReady(), qPrintable(component.errorString()));
        std::unique_ptr<QObject> host(component.createWithInitialProperties(
            {{QStringLiteral("controller"), QVariant::fromValue(m_controller.get())}}));
        QVERIFY(host);
        auto *rootItem = qobject_cast<QQuickItem *>(host.get());
        QVERIFY(rootItem);
        rootItem->setParentItem(m_view->contentItem());
        m_view->resize(1100, 140);
        m_view->show();
        QVERIFY(QTest::qWaitForWindowExposed(m_view.get()));
        const auto find = [&](const QString &name) { return named(m_view->contentItem(), name); };

        QQuickItem *notice = find(QStringLiteral("nodeExportNotice"));
        QVERIFY(notice);
        QVERIFY(!notice->isVisible());

        QVERIFY(controller().exportAsTemplate(false).isEmpty());
        QTRY_VERIFY(notice->isVisible());
        QQuickItem *label = find(QStringLiteral("nodeExportNoticeText"));
        QVERIFY(label);
        QCOMPARE(label->property("text").toString(),
                 loadedEn ? QStringLiteral("Exported 3 template lines. Text is measured with HikariSub’s fonts; in Aegisub, pieces may sit slightly differently.")
                          : QStringLiteral("Exported 3 template line(s). Text is measured with HikariSub’s fonts; in Aegisub, pieces may sit slightly differently."));

        const QString out = qEnvironmentVariable("HIKARI_BUILD_NOTICE_SHOT_DIR");
        if (!out.isEmpty()) {
            QVERIFY(QDir().mkpath(out));
            ui::SettingsStore settings;
            settings.setValue(QStringLiteral("appearance.followSystem"), false);
            ui::theme::useSettings(&settings);
            auto restore = qScopeGuard([] {
                ui::theme::useSettings(nullptr);
                QGuiApplication::setPalette(QPalette());
            });
            for (const auto &[tag, themeId] : {std::pair{QStringLiteral("light"), QStringLiteral("light")},
                                               std::pair{QStringLiteral("dark"), QStringLiteral("dark")},
                                               std::pair{QStringLiteral("hc-black"), QStringLiteral("highContrastBlack")}}) {
                settings.setValue(QStringLiteral("appearance.theme"), themeId);
                m_view->setColor(ui::theme::current().roles.background);
                QTest::qWait(150);
                QVERIFY(m_view->grabWindow().save(out + QLatin1Char('/') + tag + QStringLiteral("-mode-bar-build-notice.png")));
            }
        }

        QQuickItem *dismiss = find(QStringLiteral("nodeExportNoticeDismiss"));
        QVERIFY(dismiss);
        QVERIFY(QMetaObject::invokeMethod(dismiss, "clicked"));
        QTRY_VERIFY(!notice->isVisible());
        host.reset();
    }
};

QTEST_MAIN(NodeFormTests)
#include "node_form_tests.moc"
