#include "node_effects_controller.h"

#include "hikari/application/edit_session.h"
#include "hikari/core/ass_load.h"

#include <QAccessible>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQmlExtensionPlugin>
#include <QQuickWindow>
#include <QQuickItem>
#include <QQuickView>
#include <QTemporaryDir>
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

}

class NodeAddTests : public QObject {
    Q_OBJECT

    std::optional<application::EditSession> m_session;
    std::unique_ptr<NodeEffectsController> m_controller;
    std::unique_ptr<QQuickView> m_view;
    QTemporaryDir m_library;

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

    QQuickItem *item(const QString &name) const { return m_view ? named(m_view->contentItem(), name) : nullptr; }
    QObject *popup() const { return m_view->rootObject()->findChild<QObject *>(QStringLiteral("nodeAddPopup")); }
    QVariantList rows() const { return popup()->property("rows").toList(); }
    QVariantMap current() const { return popup()->property("current").toMap(); }

    void showCanvas()
    {
        m_view = std::make_unique<QQuickView>();
        m_view->setInitialProperties({{QStringLiteral("controller"), QVariant::fromValue(m_controller.get())}});
        m_view->loadFromModule("Hikari.Ui", "NodeGraphCanvas");
        QVERIFY2(m_view->rootObject(), qPrintable(m_view->errors().isEmpty() ? QString() : m_view->errors().front().toString()));
        m_view->setResizeMode(QQuickView::SizeRootObjectToView);
        m_view->resize(900, 600);
        m_view->show();
        m_view->requestActivate();
        QVERIFY(QTest::qWaitForWindowActive(m_view.get()));
    }

    void openAt(const QVariant &point, const QVariant &wire, const QString &text)
    {
        QVERIFY(QMetaObject::invokeMethod(popup(), "openAt", Q_ARG(QVariant, point), Q_ARG(QVariant, wire),
                                          Q_ARG(QVariant, text)));
        QTRY_VERIFY(popup()->property("opened").toBool());
    }

    void type(const QString &text)
    {
        for (const QChar c : text)
            QTest::keyClick(m_view.get(), c.toLatin1());
        QTRY_COMPARE(item(QStringLiteral("nodeAddSearch"))->property("text").toString(), text);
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
        m_controller->setLibraryFolder(std::filesystem::path(m_library.filePath(QStringLiteral("user")).toStdU16String()));
        QVERIFY(m_controller->newGraph());
    }

    void cleanup()
    {
        m_view.reset();
        m_controller.reset();
        m_session.reset();
    }

    void anEmptyQueryListsRecentThenEveryCategoryOpen()
    {
        controller().addNode(QStringLiteral("math.random"), 0, 0);
        showCanvas();
        openAt(QVariant::fromValue(QPointF(40, 40)), {}, {});
        const QVariantList all = rows();
        QCOMPARE(all.at(0).toMap().value(QStringLiteral("kind")), QStringLiteral("heading"));
        QCOMPARE(all.at(0).toMap().value(QStringLiteral("title")), QStringLiteral("Recently added"));
        QCOMPARE(all.at(1).toMap().value(QStringLiteral("entry")).toMap().value(QStringLiteral("type")),
                 QStringLiteral("math.random"));
        const auto headings = std::count_if(all.begin(), all.end(), [](const QVariant &r) {
            return r.toMap().value(QStringLiteral("kind")) == QStringLiteral("heading");
        });
        QVERIFY(headings >= 6);
        QCOMPARE(current().value(QStringLiteral("title")), all.at(1).toMap().value(QStringLiteral("title")));
        QCOMPARE(item(QStringLiteral("nodeAddPreviewTitle"))->property("text"), current().value(QStringLiteral("title")));
        QCOMPARE(item(QStringLiteral("nodeAddLead"))->property("text").toString(), QStringLiteral("Adds at the pointer"));
        QTest::keyClick(m_view.get(), Qt::Key_Down);
        QCOMPARE(popup()->property("current").toMap().value(QStringLiteral("kind")), QStringLiteral("node"));
        QVERIFY(item(QStringLiteral("nodeAddKeys"))->isVisible());
    }

    void chipsFilterAndTabMovesToTheNextOne()
    {
        showCanvas();
        openAt({}, {}, {});
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {},
                          item(QStringLiteral("nodeAddChip_colour"))->mapToScene(QPointF(4, 4)).toPoint());
        QCOMPARE(popup()->property("chip").toString(), QStringLiteral("colour"));
        QCOMPARE(current().value(QStringLiteral("kind")), QStringLiteral("node"));
        for (const QVariant &r : rows())
            if (r.toMap().value(QStringLiteral("kind")) == QStringLiteral("node"))
                QCOMPARE(r.toMap().value(QStringLiteral("entry")).toMap().value(QStringLiteral("category")),
                         QStringLiteral("colours"));
        item(QStringLiteral("nodeAddSearch"))->forceActiveFocus();
        QTest::keyClick(m_view.get(), Qt::Key_Tab);
        QCOMPARE(popup()->property("chip").toString(), QStringLiteral("tags"));
        QCOMPARE(current().value(QStringLiteral("kind")), QStringLiteral("node"));
        QTest::keyClick(m_view.get(), Qt::Key_Backtab, Qt::ShiftModifier);
        QCOMPARE(popup()->property("chip").toString(), QStringLiteral("colour"));
    }

    void typingFindsNodesByNameOrSummary()
    {
        showCanvas();
        openAt({}, {}, {});
        type(QStringLiteral("fade"));
        const int count = popup()->property("resultCount").toInt();
        QVERIFY(count > 0);
        for (const QVariant &r : rows()) {
            const QVariantMap entry = r.toMap().value(QStringLiteral("entry")).toMap();
            QVERIFY(entry.value(QStringLiteral("title")).toString().contains(QStringLiteral("fade"), Qt::CaseInsensitive)
                    || entry.value(QStringLiteral("summary")).toString().contains(QStringLiteral("fade"), Qt::CaseInsensitive));
        }
        QVERIFY(item(QStringLiteral("nodeAddLead"))->property("text").toString().startsWith(QString::number(count)));
    }

    void aSummaryShowsItsCodeAsCodeAndReadsWithoutBackticks()
    {
        const bool wasActive = QAccessible::isActive();
        QAccessible::setActive(true);
        auto restore = qScopeGuard([&] { QAccessible::setActive(wasActive); });
        showCanvas();
        openAt({}, {}, {});
        type(QStringLiteral("transform"));
        QCOMPARE(current().value(QStringLiteral("title")).toString(), QStringLiteral("Transform"));
        QQuickItem *summary = item(QStringLiteral("nodeAddPreviewSummary"));
        const QString shown = summary->property("text").toString();
        QVERIFY2(!shown.contains(u'`'), qPrintable(shown));
        QCOMPARE(shown.count(QStringLiteral("background-color")), 2);
        QAccessibleInterface *read = QAccessible::queryAccessibleInterface(summary);
        QVERIFY(read);
        QCOMPARE(read->text(QAccessible::Name), QStringLiteral("\\t over tags after before; t1 and t2 when timed, accel when it is not 1."));
    }

    void aNameMatchRanksAboveADescriptionOnlyMatch()
    {
        showCanvas();
        openAt({}, {}, {});
        type(QStringLiteral("ran"));
        const QVariantList all = rows();
        const auto named = [](const QVariant &r) {
            return r.toMap().value(QStringLiteral("title")).toString().contains(QStringLiteral("ran"), Qt::CaseInsensitive);
        };
        const auto firstUnnamed = std::find_if_not(all.begin(), all.end(), named);
        QVERIFY(firstUnnamed != all.begin());
        QVERIFY(firstUnnamed != all.end());
        QVERIFY(std::none_of(firstUnnamed, all.end(), named));
        QVERIFY(named(QVariant(current())));
        const auto particles = std::find_if(all.begin(), all.end(), [](const QVariant &r) {
            return r.toMap().value(QStringLiteral("title")) == QStringLiteral("Particles");
        });
        QVERIFY(particles != all.end());
        QVariant hint;
        QVERIFY(QMetaObject::invokeMethod(popup(), "trailing", Q_RETURN_ARG(QVariant, hint), Q_ARG(QVariant, *particles)));
        QVERIFY2(hint.toString().endsWith(QStringLiteral("in its description")), qPrintable(hint.toString()));
    }

    void aDroppedWireKeepsTheNodesThatTakeIt()
    {
        const QString random = controller().addNode(QStringLiteral("math.random"), 0, 0);
        showCanvas();
        const QVariantMap wire{{QStringLiteral("fromNode"), random}, {QStringLiteral("fromPort"), QStringLiteral("value")},
                               {QStringLiteral("type"), QStringLiteral("Number")}};
        openAt(QVariant::fromValue(QPointF(300, 200)), wire, {});
        QCOMPARE(rows().front().toMap().value(QStringLiteral("title")).toString(),
                 QStringLiteral("Nodes with a Number input, for random › value"));
        const QVariantMap fits = controller().inputsTaking(QStringLiteral("Number"));
        for (const QVariant &r : rows().mid(1))
            QVERIFY(fits.contains(r.toMap().value(QStringLiteral("entry")).toMap().value(QStringLiteral("type")).toString()));
        QVERIFY(!item(QStringLiteral("nodeAddChip_all")));
        const qsizetype before = controller().nodes().size(), wires = controller().wires().size();
        QTest::keyClick(m_view.get(), Qt::Key_Return);
        QTRY_VERIFY(!popup()->property("visible").toBool());
        QCOMPARE(controller().nodes().size(), before + 1);
        QCOMPARE(controller().wires().size(), wires + 1);
    }

    void insertingIntoAWireKeepsTheNodesThatFitBothEnds()
    {
        const QString random = controller().addNode(QStringLiteral("math.random"), 0, 0);
        const QString transform = controller().addNode(QStringLiteral("tags.transform"), 300, 0);
        QVERIFY(controller().connectPorts(random, QStringLiteral("value"), transform, QStringLiteral("accel")).isEmpty());
        showCanvas();
        QVariant wire;
        for (const QVariant &w : controller().wires())
            if (w.toMap().value(QStringLiteral("fromNode")) == random)
                wire = w;
        QVERIFY(wire.isValid());
        QVERIFY(QMetaObject::invokeMethod(popup(), "openForInsert", Q_ARG(QVariant, QVariant::fromValue(QPointF(200, 100))),
                                          Q_ARG(QVariant, wire)));
        QTRY_VERIFY(popup()->property("opened").toBool());
        QCOMPARE(rows().front().toMap().value(QStringLiteral("title")).toString(),
                 QStringLiteral("Nodes that fit random › value → transform › accel"));
        const QVariantMap feeding = controller().outputsFeeding(transform, QStringLiteral("accel"));
        QVERIFY(rows().size() > 1);
        for (const QVariant &r : rows().mid(1))
            QVERIFY(feeding.contains(r.toMap().value(QStringLiteral("entry")).toMap().value(QStringLiteral("type")).toString()));
        QVERIFY(!popup()->property("into").isNull());
        QVERIFY(popup()->property("from").isNull());
        QTest::keyClick(m_view.get(), Qt::Key_Return, Qt::ShiftModifier);
        QTRY_VERIFY(!popup()->property("visible").toBool());
    }

    void shiftEnterAddsAndKeepsThePopupOpen()
    {
        showCanvas();
        openAt(QVariant::fromValue(QPointF(100, 100)), {}, {});
        type(QStringLiteral("random"));
        const qsizetype before = controller().nodes().size();
        QTest::keyClick(m_view.get(), Qt::Key_Return, Qt::ShiftModifier);
        QCOMPARE(controller().nodes().size(), before + 1);
        QVERIFY(popup()->property("visible").toBool());
        QCOMPARE(item(QStringLiteral("nodeAddSearch"))->property("text").toString(), QString());
        QCOMPARE(popup()->property("at").toPointF(), QPointF(124, 124));
        type(QStringLiteral("random"));
        QTest::keyClick(m_view.get(), Qt::Key_Return);
        QTRY_VERIFY(!popup()->property("visible").toBool());
        QCOMPARE(controller().nodes().size(), before + 2);
    }

    void aSnippetGoesInAsOneGroup()
    {
        controller().addNode(QStringLiteral("math.random"), 0, 0);
        controller().commit();
        QVERIFY(controller().renameGraph(QStringLiteral("Sparkle")));
        QVERIFY(controller().saveToLibrary(QStringLiteral("user")));
        QVERIFY(controller().newGraph());
        const qsizetype before = controller().nodes().size();
        showCanvas();
        openAt(QVariant::fromValue(QPointF(100, 100)), {}, {});
        type(QStringLiteral("sparkle"));
        QCOMPARE(current().value(QStringLiteral("kind")), QStringLiteral("snippet"));
        QCOMPARE(item(QStringLiteral("nodeAddPreviewTitle"))->property("text").toString(), QStringLiteral("Sparkle"));
        QTest::keyClick(m_view.get(), Qt::Key_Return);
        QTRY_VERIFY(!popup()->property("visible").toBool());
        QCOMPARE(controller().selection(), QStringList{QStringLiteral("Sparkle")});
        QCOMPARE(controller().nodes().size(), before + 1);
    }

    void manageLibraryShowsBothTiersAndAMoveClashOffersRename()
    {
        controller().setProjectFolder(std::filesystem::path(m_library.filePath(QStringLiteral("project")).toStdU16String()));
        controller().addNode(QStringLiteral("math.random"), 0, 0);
        controller().commit();
        QVERIFY(controller().renameGraph(QStringLiteral("Sparkle")));
        QVERIFY(controller().saveToLibrary(QStringLiteral("user")));
        QVERIFY(controller().saveToLibrary(QStringLiteral("project")));
        QVERIFY(controller().renameGraph(QStringLiteral("Rain")));
        QVERIFY(controller().saveToLibrary(QStringLiteral("user")));
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.loadFromModule("Hikari.Ui", "NodeLibraryDialog");
        std::unique_ptr<QObject> created(component.createWithInitialProperties(
            {{QStringLiteral("controller"), QVariant::fromValue(m_controller.get())}}));
        auto *dialog = qobject_cast<QQuickWindow *>(created.get());
        QVERIFY2(dialog, qPrintable(component.errorString()));
        QVERIFY(QMetaObject::invokeMethod(dialog, "show"));
        QVERIFY(QTest::qWaitForWindowExposed(dialog));
        dialog->requestActivate();
        QVERIFY(QTest::qWaitForWindowActive(dialog));
        const auto inDialog = [&](const QString &name) { return named(dialog->contentItem(), name); };
        QCOMPARE(dialog->property("rows").toList().size(), 3);
        QVERIFY(QMetaObject::invokeMethod(dialog, "select", Q_ARG(QVariant, QStringLiteral("user")),
                                          Q_ARG(QVariant, QStringLiteral("Sparkle"))));
        QTRY_VERIFY(inDialog(QStringLiteral("nodeLibraryMove")));
        QCOMPARE(inDialog(QStringLiteral("nodeLibraryMove"))->property("text").toString(), QStringLiteral("Move to project"));
        QVERIFY(QMetaObject::invokeMethod(dialog, "move"));
        QCOMPARE(inDialog(QStringLiteral("nodeLibraryProblem"))->property("text").toString(),
                 QStringLiteral("This project already has “Sparkle”. Rename one of them, then move it."));
        QQuickItem *rename = inDialog(QStringLiteral("nodeLibraryRefusalRename"));
        QVERIFY(rename && rename->isVisible());
        QTest::mouseClick(dialog, Qt::LeftButton, {}, rename->mapToScene(QPointF(rename->width() / 2, rename->height() / 2)).toPoint());
        QTRY_VERIFY(dialog->property("renaming").toBool());
        QTRY_VERIFY(inDialog(QStringLiteral("nodeLibraryName")) && inDialog(QStringLiteral("nodeLibraryName"))->hasActiveFocus());
        QVERIFY(controller().libraryHolds(QStringLiteral("user"), QStringLiteral("Sparkle")));
        QVERIFY(QMetaObject::invokeMethod(dialog, "select", Q_ARG(QVariant, QStringLiteral("user")),
                                          Q_ARG(QVariant, QStringLiteral("Rain"))));
        QVERIFY(QMetaObject::invokeMethod(dialog, "move"));
        QVERIFY(controller().libraryHolds(QStringLiteral("project"), QStringLiteral("Rain")));
        QVERIFY(!controller().libraryHolds(QStringLiteral("user"), QStringLiteral("Rain")));
    }

    void aSnippetsPreviewSaysWhereItIsAndHowManyNodes()
    {
        controller().addNode(QStringLiteral("math.random"), 0, 0);
        controller().commit();
        QVERIFY(controller().renameGraph(QStringLiteral("Sparkle")));
        QVERIFY(controller().saveToLibrary(QStringLiteral("user")));
        const int nodes = controller().snippetNodeCount(QStringLiteral("user"), QStringLiteral("Sparkle"));
        QVERIFY(nodes > 1);
        QTranslator english;
        QVERIFY(english.load(QStringLiteral(HIKARI_EN_CATALOG)));
        QCoreApplication::installTranslator(&english);
        auto removeEnglish = qScopeGuard([&] { QCoreApplication::removeTranslator(&english); });
        showCanvas();
        openAt({}, {}, {});
        type(QStringLiteral("sparkle"));
        QCOMPARE(item(QStringLiteral("nodeAddPreviewSummary"))->property("text").toString(),
                 QStringLiteral("Saved in your library. Its %1 nodes go in as one group.").arg(nodes));
    }

    void aTallPreviewScrollsInsideThePopup()
    {
        showCanvas();
        openAt({}, {}, {});
        type(QStringLiteral("particles"));
        QCOMPARE(current().value(QStringLiteral("entry")).toMap().value(QStringLiteral("type")).toString(), QStringLiteral("units.particles"));
        QQuickItem *scroller = item(QStringLiteral("nodeAddPreviewScroller"));
        QTRY_VERIFY(scroller->property("contentHeight").toReal() > scroller->height());
        auto *box = qobject_cast<QQuickItem *>(popup()->property("contentItem").value<QObject *>());
        QVERIFY(scroller->mapToItem(box, QPointF(0, scroller->height())).y() <= box->height());
    }

    void insertingSaysWhereTheNodeGoes()
    {
        const QString random = controller().addNode(QStringLiteral("math.random"), 0, 0);
        const QString transform = controller().addNode(QStringLiteral("tags.transform"), 300, 0);
        QVERIFY(controller().connectPorts(random, QStringLiteral("value"), transform, QStringLiteral("accel")).isEmpty());
        showCanvas();
        QVariant wire;
        for (const QVariant &w : controller().wires())
            if (w.toMap().value(QStringLiteral("fromNode")) == random)
                wire = w;
        QVERIFY(QMetaObject::invokeMethod(popup(), "openForInsert", Q_ARG(QVariant, QVariant::fromValue(QPointF(200, 100))),
                                          Q_ARG(QVariant, wire)));
        QTRY_VERIFY(popup()->property("opened").toBool());
        QCOMPARE(item(QStringLiteral("nodeAddLead"))->property("text").toString(),
                 QStringLiteral("Inserts between random › value and transform › accel"));
    }
};

QTEST_MAIN(NodeAddTests)
#include "node_add_tests.moc"
