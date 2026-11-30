#include "node_effects_controller.h"

#include "hikari/application/edit_session.h"
#include "hikari/application/hotkeys.h"
#include "hikari/core/ass_load.h"

#include <QKeyEvent>
#include <QKeySequence>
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

class DefaultNodeGraphKeys : public QObject {
    Q_OBJECT

public:
    Q_INVOKABLE QString actionFor(int window, int key, int modifiers) const
    {
        if (window != application::NodeGraphHotkey)
            return {};
        const QKeySequence pressed(QKeyCombination(Qt::KeyboardModifiers(modifiers & ~Qt::KeypadModifier), Qt::Key(key)));
        for (const auto &[id, hotkey] : application::defaultHotkeys())
            if (id.type == application::NodeGraphHotkey
                && QKeySequence(QString::fromStdString(application::qtKeysOfAccel(hotkey.accel))) == pressed)
            {
                const std::string_view symbol = application::hotkeySymbol(id.id);
                return QString::fromUtf8(symbol.data(), qsizetype(symbol.size()));
            }
        return {};
    }
};

class NodeCanvasTests : public QObject {
    Q_OBJECT

    std::optional<application::EditSession> m_session;
    std::unique_ptr<NodeEffectsController> m_controller;
    DefaultNodeGraphKeys m_keys;
    std::unique_ptr<QQuickView> m_view;

    NodeEffectsController &controller() { return *m_controller; }
    QObject *canvas() const { return m_view->rootObject(); }
    QQuickItem *keyTarget() const { return canvas()->property("keyTarget").value<QQuickItem *>(); }

    static QQuickItem *named(QQuickItem *from, const QString &name)
    {
        if (!from || from->objectName() == name)
            return from;
        for (QQuickItem *child : from->childItems())
            if (QQuickItem *found = named(child, name))
                return found;
        return nullptr;
    }

    void showCanvas()
    {
        m_view = std::make_unique<QQuickView>();
        m_view->setInitialProperties({{QStringLiteral("controller"), QVariant::fromValue(m_controller.get())},
                                      {QStringLiteral("hotkeys"), QVariant::fromValue<QObject *>(&m_keys)}});
        m_view->loadFromModule("Hikari.Ui", "NodeGraphCanvas");
        QVERIFY2(m_view->rootObject(), qPrintable(m_view->errors().isEmpty() ? QString() : m_view->errors().front().toString()));
        m_view->setResizeMode(QQuickView::SizeRootObjectToView);
        m_view->resize(800, 600);
        m_view->show();
        QVERIFY(QTest::qWaitForWindowExposed(m_view.get()));
        keyTarget()->forceActiveFocus();
        QTRY_VERIFY(keyTarget()->hasActiveFocus());
    }

    void press(Qt::Key key, Qt::KeyboardModifiers modifiers = Qt::NoModifier)
    {
        QTest::keyClick(m_view.get(), key, modifiers);
    }

    bool claims(Qt::Key key, Qt::KeyboardModifiers modifiers)
    {
        QKeyEvent probe(QEvent::ShortcutOverride, key, modifiers);
        probe.setAccepted(false);
        QCoreApplication::sendEvent(keyTarget(), &probe);
        return probe.isAccepted();
    }

    QVariantMap wireInto(const QString &node, const QString &port) const
    {
        for (const QVariant &w : m_controller->wires())
            if (w.toMap().value(QStringLiteral("toNode")).toString() == node && w.toMap().value(QStringLiteral("toPort")).toString() == port)
                return w.toMap();
        return {};
    }

    QPointF onScreen(const QPointF &world) const
    {
        const double zoom = canvas()->property("zoom").toDouble();
        return {world.x() * zoom + canvas()->property("panX").toDouble(), world.y() * zoom + canvas()->property("panY").toDouble()};
    }

    QPointF alongWire(const QVariantMap &wire, double t) const
    {
        QVariant ends, point;
        QMetaObject::invokeMethod(canvas(), "wireEnds", Q_RETURN_ARG(QVariant, ends), Q_ARG(QVariant, wire));
        QMetaObject::invokeMethod(canvas(), "wirePoint", Q_RETURN_ARG(QVariant, point), Q_ARG(QVariant, ends), Q_ARG(QVariant, t));
        return onScreen(point.toPointF());
    }

    QObject *popup(const QString &name) const { return m_view->rootObject()->findChild<QObject *>(name); }

    void wireTwoNodes(QString &from, QString &to)
    {
        from = controller().addNode(QStringLiteral("values.number"), 4500, 5000);
        to = controller().addNode(QStringLiteral("math.calculate"), 5000, 5000);
        QCOMPARE(controller().connectPorts(from, QStringLiteral("value"), to, QStringLiteral("a")), QString());
        controller().commit();
        showCanvas();
        QTRY_VERIFY(canvas()->property("zoom").toDouble() < 1.0);
        QTest::qWait(100);
        canvas()->setProperty("zoom", 1.0);
        QVERIFY(QMetaObject::invokeMethod(canvas(), "centreOn", Q_ARG(QVariant, to)));
        QQuickItem *card = nullptr;
        QTRY_VERIFY((card = named(m_view->contentItem(), QStringLiteral("node_") + to)) != nullptr);
        const QPointF scene = card->mapToScene(QPointF(0, 0));
        QVERIFY2(QLineF(scene, onScreen(positionOf(to))).length() < 1,
                 qPrintable(QStringLiteral("card at %1,%2, expected %3,%4, zoom %5")
                                .arg(scene.x()).arg(scene.y()).arg(onScreen(positionOf(to)).x()).arg(onScreen(positionOf(to)).y())
                                .arg(canvas()->property("zoom").toDouble())));
    }

    QPointF positionOf(const QString &id) const
    {
        for (const QVariant &n : m_controller->nodes())
            if (n.toMap().value(QStringLiteral("id")).toString() == id)
                return {n.toMap().value(QStringLiteral("x")).toDouble(), n.toMap().value(QStringLiteral("y")).toDouble()};
        return {-1, -1};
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
        QVERIFY(m_controller->newGraph());
    }

    void cleanup()
    {
        m_view.reset();
        m_controller.reset();
        m_session.reset();
    }

    void boundKeysAreClaimedAheadOfGlobalShortcuts()
    {
        showCanvas();
        QVERIFY(claims(Qt::Key_G, Qt::ControlModifier));
        QVERIFY(claims(Qt::Key_Left, Qt::NoModifier));
        QVERIFY(claims(Qt::Key_Home, Qt::NoModifier));
        QVERIFY(!claims(Qt::Key_S, Qt::ControlModifier));
        QVERIFY(!claims(Qt::Key_Escape, Qt::NoModifier));
    }

    void selectAllGroupAndGoInAndOut()
    {
        const QString a = controller().addNode(QStringLiteral("math.random"), 0, 0);
        const QString b = controller().addNode(QStringLiteral("math.random"), 200, 0);
        controller().commit();
        showCanvas();
        press(Qt::Key_A, Qt::ControlModifier);
        QCOMPARE(controller().selection().size(), qsizetype(controller().nodes().size()));
        QVERIFY(controller().selection().contains(a) && controller().selection().contains(b));
        controller().setSelection({a, b});
        press(Qt::Key_G, Qt::ControlModifier);
        QTRY_VERIFY(positionOf(a) == QPointF(-1, -1));
        const QString group = controller().selected();
        QVERIFY(!group.isEmpty());
        press(Qt::Key_Return);
        QTRY_COMPARE(controller().path(), QStringList{group});
        press(Qt::Key_Backspace);
        QTRY_VERIFY(controller().path().isEmpty());
    }

    void deleteRemovesTheSelection()
    {
        const QString a = controller().addNode(QStringLiteral("math.random"), 0, 0);
        controller().commit();
        showCanvas();
        controller().setSelection({a});
        press(Qt::Key_Delete);
        QTRY_COMPARE(positionOf(a), QPointF(-1, -1));
    }

    void arrowsPickTheNearestNodeAndCtrlArrowsMoveIt()
    {
        const QString left = controller().addNode(QStringLiteral("math.random"), 5000, 5000);
        const QString right = controller().addNode(QStringLiteral("math.random"), 5300, 5000);
        controller().commit();
        showCanvas();
        controller().setSelection({left});
        press(Qt::Key_Right);
        QCOMPARE(controller().selected(), right);
        press(Qt::Key_Left);
        QCOMPARE(controller().selected(), left);
        press(Qt::Key_Down, Qt::ControlModifier);
        QTRY_COMPARE(positionOf(left), QPointF(5000, 5020));
    }

    void zoomKeysFitAndFrame()
    {
        const QString a = controller().addNode(QStringLiteral("math.random"), 0, 0);
        controller().addNode(QStringLiteral("math.random"), 1600, 1200);
        controller().commit();
        showCanvas();
        press(Qt::Key_0, Qt::ControlModifier);
        QCOMPARE(canvas()->property("zoom").toDouble(), 1.0);
        press(Qt::Key_Equal, Qt::ControlModifier);
        QCOMPARE(canvas()->property("zoom").toDouble(), 1.25);
        press(Qt::Key_Minus, Qt::ControlModifier);
        QCOMPARE(canvas()->property("zoom").toDouble(), 1.0);
        press(Qt::Key_Home);
        const double fitted = canvas()->property("zoom").toDouble();
        QVERIFY(fitted < 0.5);
        controller().setSelection({a});
        press(Qt::Key_F);
        QCOMPARE(canvas()->property("zoom").toDouble(), 1.0);
    }

    void aClickedWireIsSelectedAndDeleteDisconnectsIt()
    {
        QString from, to;
        wireTwoNodes(from, to);
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, alongWire(wireInto(to, QStringLiteral("a")), 0.15).toPoint());
        QTRY_VERIFY(!canvas()->property("selectedWire").isNull());
        QVERIFY(controller().selection().isEmpty());
        press(Qt::Key_Delete);
        QTRY_VERIFY(wireInto(to, QStringLiteral("a")).isEmpty());
        QVERIFY(positionOf(from) != QPointF(-1, -1));
    }

    void thePlusOnAWirePutsTheChosenNodeInIt()
    {
        QString from, to;
        wireTwoNodes(from, to);
        auto *plus = named(m_view->contentItem(), QStringLiteral("nodeWireInsert"));
        QVERIFY(plus);
        canvas()->setProperty("zoom", 0.15);
        canvas()->setProperty("hoveredWire", wireInto(to, QStringLiteral("a")));
        QVERIFY(!plus->isVisible());
        canvas()->setProperty("zoom", 1.0);
        QVERIFY(plus->isVisible());
        canvas()->setProperty("hoveredWire", QVariant::fromValue(nullptr));
        QVERIFY(QMetaObject::invokeMethod(canvas(), "centreOn", Q_ARG(QVariant, to)));

        const QPoint middle = alongWire(wireInto(to, QStringLiteral("a")), 0.5).toPoint();
        QTest::mouseMove(m_view.get(), middle - QPoint(0, 1));
        QTest::mouseMove(m_view.get(), middle);
        QTRY_VERIFY(plus->isVisible());
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, middle);
        QObject *add = popup(QStringLiteral("nodeAddPopup"));
        QTRY_VERIFY(add->property("visible").toBool());
        QVERIFY(!add->property("into").isNull());
        QVariant added;
        QMetaObject::invokeMethod(canvas(), "addAt", Q_RETURN_ARG(QVariant, added), Q_ARG(QVariant, QStringLiteral("math.calculate")));
        const QString calc = added.toString();
        QVERIFY(!calc.isEmpty());
        QCOMPARE(wireInto(calc, QStringLiteral("a")).value(QStringLiteral("fromNode")).toString(), from);
        QCOMPARE(wireInto(to, QStringLiteral("a")).value(QStringLiteral("fromNode")).toString(), calc);
    }

    void aNodeDroppedOnAWireGoesIntoIt()
    {
        QString from, to;
        wireTwoNodes(from, to);
        const QString calc = controller().addNode(QStringLiteral("math.calculate"), 4850, 5300);
        controller().commit();
        QTRY_VERIFY(named(m_view->contentItem(), QStringLiteral("node_") + calc));
        const QPointF target = alongWire(wireInto(to, QStringLiteral("a")), 0.5);
        const QPoint grab = onScreen(QPointF(4850 + 78, 5300 + 15)).toPoint();
        QTest::mousePress(m_view.get(), Qt::LeftButton, {}, grab);
        for (int i = 1; i <= 10; ++i)
            QTest::mouseMove(m_view.get(), (QPointF(grab) + (target - QPointF(grab)) * (i / 10.0)).toPoint());
        QQuickItem *card = named(m_view->contentItem(), QStringLiteral("node_") + calc);
        const QPointF header = card->mapToScene(QPointF(78, 15));
        const QPoint last = (target + (target - header)).toPoint();
        QTest::mouseMove(m_view.get(), last);
        QTRY_VERIFY(!canvas()->property("landingWire").isNull());
        QTest::mouseRelease(m_view.get(), Qt::LeftButton, {}, last);
        QTRY_COMPARE(wireInto(to, QStringLiteral("a")).value(QStringLiteral("fromNode")).toString(), calc);
        QCOMPARE(wireInto(calc, QStringLiteral("a")).value(QStringLiteral("fromNode")).toString(), from);
    }

    void rightClickOpensTheNodeMenuAndF2RenamesInPlace()
    {
        QString from, to;
        wireTwoNodes(from, to);
        const QPoint card = onScreen(QPointF(5000 + 78, 5000 + 15)).toPoint();
        QTest::mouseClick(m_view.get(), Qt::RightButton, {}, card);
        QObject *menu = popup(QStringLiteral("nodeMenu"));
        QVERIFY(menu);
        QTRY_VERIFY(menu->property("visible").toBool());
        QCOMPARE(controller().selection(), QStringList{to});
        press(Qt::Key_Escape);
        QTRY_VERIFY(!menu->property("visible").toBool());
        keyTarget()->forceActiveFocus();
        press(Qt::Key_F2);
        QQuickItem *field = nullptr;
        QTRY_VERIFY((field = named(m_view->contentItem(), QStringLiteral("nodeRenameField"))) && field->hasActiveFocus());
        field->setProperty("text", from);
        QTRY_VERIFY(!named(m_view->contentItem(), QStringLiteral("nodeRenameProblem"))->property("text").toString().isEmpty());
        press(Qt::Key_Return);
        QCOMPARE(canvas()->property("renaming").toString(), to);
        field->setProperty("text", QStringLiteral("sum"));
        press(Qt::Key_Return);
        QTRY_COMPARE(canvas()->property("renaming").toString(), QString());
        QVERIFY(positionOf(QStringLiteral("sum")) != QPointF(-1, -1));
        QCOMPARE(wireInto(QStringLiteral("sum"), QStringLiteral("a")).value(QStringLiteral("fromNode")).toString(), from);
        QTRY_VERIFY(keyTarget()->hasActiveFocus());

        QTest::mouseClick(m_view.get(), Qt::RightButton, {}, card);
        QTRY_VERIFY(menu->property("visible").toBool());
        QQuickItem *rename = named(m_view->contentItem(), QStringLiteral("nodeMenuRename"));
        QVERIFY(rename);
        QTRY_VERIFY(rename->isVisible() && rename->height() > 0);
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, rename->mapToScene(QPointF(rename->width() / 2, rename->height() / 2)).toPoint());
        QTRY_VERIFY(!menu->property("visible").toBool());
        QTRY_VERIFY((field = named(m_view->contentItem(), QStringLiteral("nodeRenameField"))) && field->hasActiveFocus());
        QCOMPARE(canvas()->property("renaming").toString(), QStringLiteral("sum"));
        press(Qt::Key_Escape);
        QTRY_COMPARE(canvas()->property("renaming").toString(), QString());
        QVERIFY(positionOf(QStringLiteral("sum")) != QPointF(-1, -1));
    }

    void theMenuKeyOpensTheMenuForWhatIsSelected()
    {
        QString from, to;
        wireTwoNodes(from, to);
        controller().setSelection({});
        press(Qt::Key_Menu);
        QObject *canvasMenu = popup(QStringLiteral("nodeCanvasMenu"));
        QTRY_VERIFY(canvasMenu->property("visible").toBool());
        press(Qt::Key_Escape);
        QTRY_VERIFY(!canvasMenu->property("visible").toBool());
        keyTarget()->forceActiveFocus();
        controller().setSelection({to});
        press(Qt::Key_F10, Qt::ShiftModifier);
        QObject *nodeMenu = popup(QStringLiteral("nodeMenu"));
        QTRY_VERIFY(nodeMenu->property("visible").toBool());
    }

    void aboutOpensTheGuideAtTheNode()
    {
        QString opened;
        controller().setUrlOpener([&](const QUrl &url) {
            opened = url.fragment();
            return true;
        });
        QString from, to;
        wireTwoNodes(from, to);
        controller().setSelection({});
        QVERIFY(!claims(Qt::Key_F1, Qt::NoModifier));
        QVERIFY(!claims(Qt::Key_F2, Qt::NoModifier));
        controller().setSelection({from, to});
        QVERIFY(!claims(Qt::Key_F1, Qt::NoModifier));
        QVERIFY(!claims(Qt::Key_F2, Qt::NoModifier));
        controller().setSelection({to});
        QVERIFY(claims(Qt::Key_F1, Qt::NoModifier));
        QVERIFY(claims(Qt::Key_F2, Qt::NoModifier));
        press(Qt::Key_F1);
        QCOMPARE(opened, QStringLiteral("node-math-calculate"));
    }

    void unboundLettersStillOpenAddNodeWithTheLetter()
    {
        showCanvas();
        press(Qt::Key_Q);
        QObject *add = m_view->rootObject()->findChild<QObject *>(QStringLiteral("nodeAddPopup"));
        QVERIFY(add);
        QTRY_VERIFY(add->property("visible").toBool());
        auto *search = named(m_view->contentItem(), QStringLiteral("nodeAddSearch"));
        QVERIFY(search);
        QCOMPARE(search->property("text").toString(), QStringLiteral("q"));
        press(Qt::Key_Escape);
        QTRY_VERIFY(!add->property("visible").toBool());
        keyTarget()->forceActiveFocus();
        press(Qt::Key_A, Qt::ShiftModifier);
        QTRY_VERIFY(add->property("visible").toBool());
        QCOMPARE(named(m_view->contentItem(), QStringLiteral("nodeAddSearch"))->property("text").toString(), QString());
    }
};

QTEST_MAIN(NodeCanvasTests)
#include "node_canvas_tests.moc"
