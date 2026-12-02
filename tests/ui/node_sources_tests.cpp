#include "node_effects_controller.h"

#include "hikari/application/edit_session.h"
#include "hikari/application/node_effects.h"
#include "hikari/application/node_graph.h"
#include "hikari/application/node_graph_editing.h"
#include "hikari/application/typesetting_graphs.h"
#include "hikari/core/ass_load.h"

#include <QAccessible>
#include <QQmlExtensionPlugin>
#include <QQuickItem>
#include <QQuickView>
#include <QtTest>

#include <cstring>
#include <optional>

Q_IMPORT_QML_PLUGIN(Hikari_UiPlugin)

using namespace hikari;
using ui::NodeEffectsController;

namespace {

constexpr QSize kSourceLinesAt1280x800{640, 356};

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

int shakeIndex()
{
    const auto all = application::typesettingGraphs();
    for (std::size_t i = 0; i < all.size(); ++i)
        if (all[i].id == "shake")
            return int(i);
    return -1;
}

}

class NodeSourcesTests : public QObject {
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

    QQuickItem *item(const QString &name) const { return m_view ? named(m_view->rootObject(), name) : nullptr; }

    void click(const QString &name)
    {
        QQuickItem *target = item(name);
        QVERIFY2(target, qPrintable(name));
        QTRY_VERIFY(target->isVisible() && target->isEnabled());
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {},
                          target->mapToScene(QPointF(target->width() / 2, target->height() / 2)).toPoint());
    }

    int shownRows() const { return m_view->rootObject()->property("rows").toList().size(); }

    void showPanel()
    {
        m_view = std::make_unique<QQuickView>();
        m_view->setInitialProperties({{QStringLiteral("controller"), QVariant::fromValue(m_controller.get())}});
        m_view->loadFromModule("Hikari.Ui", "NodeSourceLines");
        QVERIFY2(m_view->rootObject(), qPrintable(m_view->errors().isEmpty() ? QString() : m_view->errors().front().toString()));
        m_view->setResizeMode(QQuickView::SizeRootObjectToView);
        m_view->resize(520, 520);
        m_view->show();
        QVERIFY(QTest::qWaitForWindowExposed(m_view.get()));
    }

private slots:
    void init()
    {
        m_session.emplace(fixture());
        m_controller = std::make_unique<NodeEffectsController>();
        m_controller->setSessionSource([this] { return &*m_session; });
        m_controller->setEditable(true);
        m_controller->setDelays(0, 60000);
        m_controller->setShown(true);
        QTest::failOnWarning(QRegularExpression(QStringLiteral("Binding loop")));
    }

    void cleanup()
    {
        m_view.reset();
        m_controller.reset();
        m_session.reset();
    }

    void eachLineHasATickItsNumberStyleAndTextAndSpaceTicksTheSelection()
    {
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        showPanel();
        QTRY_COMPARE(shownRows(), 4);
        QCOMPARE(item(QStringLiteral("nodeSourceStyle_2"))->property("text").toString(), QStringLiteral("Other"));
        QVERIFY(!item(QStringLiteral("nodeSourceTick_0"))->property("checked").toBool());
        click(QStringLiteral("nodeSourceTick_0"));
        QTRY_COMPARE(controller().chosenCount(), 1);
        QTRY_VERIFY(item(QStringLiteral("nodeSourceTick_0"))->property("checked").toBool());

        click(QStringLiteral("nodeSource_2"));
        QTest::mouseClick(m_view.get(), Qt::LeftButton, Qt::ShiftModifier,
                          item(QStringLiteral("nodeSource_3"))->mapToScene(QPointF(200, 4)).toPoint());
        QCOMPARE(controller().sourceSelection().size(), 2);
        QTest::keyClick(m_view.get(), Qt::Key_Space);
        QCOMPARE(controller().chosenCount(), 3);
        QTest::keyClick(m_view.get(), Qt::Key_Space);
        QCOMPARE(controller().chosenCount(), 1);

        QQuickItem *row = item(QStringLiteral("nodeSource_0"));
        QAccessible::setActive(true);
        QAccessibleInterface *a = QAccessible::queryAccessibleInterface(row);
        QVERIFY(a && a->state().checkable && a->state().checked);
    }

    void theStyleTextAndChosenFiltersNarrowTheList()
    {
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        controller().setChosen({qulonglong(m_session->document().lines()[1]->id.value)}, true);
        showPanel();
        QObject *root = m_view->rootObject();
        root->setProperty("styleFilter", QStringLiteral("Other"));
        QTRY_COMPARE(shownRows(), 1);
        root->setProperty("styleFilter", QString());
        root->setProperty("textFilter", QStringLiteral("0:00:10"));
        QTRY_COMPARE(shownRows(), 1);
        root->setProperty("textFilter", QString());
        click(QStringLiteral("nodeSourceShownChosen"));
        QTRY_COMPARE(shownRows(), 1);
        click(QStringLiteral("nodeSourceShownAll"));
        QTRY_COMPARE(shownRows(), 4);
    }

    void chooseAllOfTheStyleClearAndUseTheGridsSelection()
    {
        const auto lines = m_session->document().lines();
        m_session->setSelection({lines[2]->id, {lines[2]->id, lines[3]->id}, {}, {}});
        controller().setShown(false);
        controller().setShown(true);
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        showPanel();
        m_view->rootObject()->setProperty("styleFilter", QStringLiteral("Romaji"));
        QTRY_VERIFY(item(QStringLiteral("nodeSourceChooseAll"))->property("text").toString().endsWith(QStringLiteral("Romaji")));
        click(QStringLiteral("nodeSourceChooseAll"));
        QTRY_COMPARE(controller().chosenCount(), 3);
        click(QStringLiteral("nodeSourceUseGrid"));
        QTRY_COMPARE(controller().chosenCount(), 4);
        QTRY_VERIFY(!item(QStringLiteral("nodeSourceUseGrid"))->isEnabled());
        click(QStringLiteral("nodeSourceClear"));
        QTRY_COMPARE(controller().chosenCount(), 0);
    }

    void chosenLinesThatWerentFoundAreNamedUntilTheChoiceChanges()
    {
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        const core::LineId graphLine{controller().current()};
        const core::LineRecord *line = nullptr;
        for (const core::LineRecord *l : m_session->document().lines())
            if (l->id == graphLine)
                line = l;
        auto graph = application::parseGraph(std::string(line->text.begin(), line->text.end()));
        QVERIFY(graph);
        graph->sources = {application::GraphLineRef{"0:09:00.00", "0:09:01.00", "Romaji", "0123456789abcdef"}};
        QVERIFY(application::editGraph(*m_session, graphLine, *graph).has_value());
        controller().refresh();
        showPanel();
        QTRY_VERIFY(item(QStringLiteral("nodeSourcesNotFound"))->isVisible());
        click(QStringLiteral("nodeSourceTick_0"));
        QTRY_VERIFY(!item(QStringLiteral("nodeSourcesNotFound"))->isVisible());
    }

    void atTheSourceLinesSizeOf1280x800TheListKeepsThreeRowsUnderTheFiltersAndTheWarning()
    {
        QVERIFY(controller().addTypesettingGraph(shakeIndex()));
        const core::LineId graphLine{controller().current()};
        const core::LineRecord *line = nullptr, *first = nullptr;
        for (const core::LineRecord *l : m_session->document().lines()) {
            if (l->id == graphLine)
                line = l;
            if (!first && application::isTypesettingSource(*l))
                first = l;
        }
        auto graph = application::parseGraph(std::string(line->text.begin(), line->text.end()));
        QVERIFY(graph);
        graph->sources = {application::lineRef(*first), application::GraphLineRef{"0:09:00.00", "0:09:01.00", "Romaji", "0123456789abcdef"}};
        QVERIFY(application::editGraph(*m_session, graphLine, *graph).has_value());
        controller().refresh();
        showPanel();
        m_view->resize(kSourceLinesAt1280x800);
        QTRY_VERIFY(item(QStringLiteral("nodeSourcesNotFound"))->isVisible());
        QTRY_VERIFY(item(QStringLiteral("nodePreviewLines"))->property("count").toInt() > 2);
        QQuickItem *root = m_view->rootObject();
        QQuickItem *list = item(QStringLiteral("nodeSourceList"));
        QQuickItem *row = item(QStringLiteral("nodeSource_0"));
        QQuickItem *actions = item(QStringLiteral("nodeSourceChooseAll"));
        QVERIFY(list && row && actions);
        QTRY_VERIFY2(list->height() >= 3 * row->height(), qPrintable(QString::number(list->height())));
        QVERIFY(actions->mapToItem(root, QPointF(0, actions->height())).y() + 4 <= list->mapToItem(root, QPointF(0, 0)).y());
        QVERIFY(list->mapToItem(root, QPointF(0, list->height())).y() <= root->height());
        QQuickItem *preview = item(QStringLiteral("nodePreviewLines"));
        QVERIFY(preview->height() >= 2 * preview->property("contentHeight").toReal() / preview->property("count").toInt() - 1);
    }
};

QTEST_MAIN(NodeSourcesTests)
#include "node_sources_tests.moc"
