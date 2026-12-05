#include "node_effects_controller.h"
#include "template_editor_controller.h"
#include "theme.h"

#include "hikari/application/edit_session.h"
#include "hikari/application/hotkeys.h"
#include "hikari/core/ass_load.h"

#include <QAccessible>
#include <QClipboard>
#include <QGuiApplication>
#include <QKeyEvent>
#include <QKeySequence>
#include <QQmlExtensionPlugin>
#include <QQuickItem>
#include <QQuickView>
#include <QtTest>

#include <algorithm>
#include <cmath>
#include <cstring>
#include <functional>
#include <optional>

Q_IMPORT_QML_PLUGIN(Hikari_UiPlugin)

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

    QQuickItem *item(const QString &name) const { return named(m_view->contentItem(), name); }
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

    void showAtFullSize(const QString &centre)
    {
        showCanvas();
        QTRY_VERIFY(canvas()->property("zoom").toDouble() < 1.0);
        QTest::qWait(100);
        canvas()->setProperty("zoom", 1.0);
        QVERIFY(QMetaObject::invokeMethod(canvas(), "centreOn", Q_ARG(QVariant, centre)));
    }

    void drag(QPointF from, QPointF to, Qt::MouseButton button, Qt::KeyboardModifiers modifiers = {},
              const std::function<void()> &during = {})
    {
        QTest::mousePress(m_view.get(), button, modifiers, from.toPoint());
        for (int i = 1; i <= 8; ++i)
            QTest::mouseMove(m_view.get(), (from + (to - from) * (i / 8.0)).toPoint());
        if (during)
            during();
        QTest::mouseRelease(m_view.get(), button, modifiers, to.toPoint());
    }

    static QStringList sorted(QStringList ids)
    {
        ids.sort();
        return ids;
    }

    static bool near(QPointF a, QPointF b) { return QLineF(a, b).length() <= 1.5; }

    QPointF pastePoint() const
    {
        QVariant point;
        QMetaObject::invokeMethod(canvas(), "pastePoint", Q_RETURN_ARG(QVariant, point));
        return point.toPointF();
    }

    QRectF frameAt(int index) const
    {
        const QVariantMap f = m_controller->frames().value(index).toMap();
        return {f.value(QStringLiteral("x")).toDouble(), f.value(QStringLiteral("y")).toDouble(),
                f.value(QStringLiteral("width")).toDouble(), f.value(QStringLiteral("height")).toDouble()};
    }

    QPointF sceneOf(const QString &name, QPointF inside) const { return item(name)->mapToScene(inside); }

    QList<QPointF> viaOf(const QString &node, const QString &port) const
    {
        QList<QPointF> out;
        for (const QVariant &p : wireInto(node, port).value(QStringLiteral("via")).toList())
            out << p.toPointF();
        return out;
    }

    bool flagOf(const QString &id, const QString &flag) const
    {
        for (const QVariant &n : m_controller->nodes())
            if (n.toMap().value(QStringLiteral("id")).toString() == id)
                return n.toMap().value(flag).toBool();
        return false;
    }

    QVariantMap inputOf(const QString &id, const QString &name) const
    {
        for (const QVariant &n : m_controller->nodes())
            if (n.toMap().value(QStringLiteral("id")).toString() == id)
                for (const QVariant &i : n.toMap().value(QStringLiteral("inputs")).toList())
                    if (i.toMap().value(QStringLiteral("name")).toString() == name)
                        return i.toMap();
        return {};
    }

    bool showsText(const QString &text) const
    {
        const std::function<bool(QQuickItem *)> shows = [&](QQuickItem *at) {
            if (at->isVisible() && at->inherits("QQuickText") && at->property("text").toString() == text)
                return true;
            return std::ranges::any_of(at->childItems(), shows);
        };
        return shows(m_view->contentItem());
    }

    QVariantMap endsOf(const QVariantMap &wire) const
    {
        QVariant ends;
        QMetaObject::invokeMethod(canvas(), "wireEnds", Q_RETURN_ARG(QVariant, ends), Q_ARG(QVariant, wire));
        return ends.toMap();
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

    void aBoxSelectsWhatItTouchesShiftAddsAndCtrlToggles()
    {
        const QString a = controller().addNode(QStringLiteral("math.random"), 5000, 5000);
        const QString b = controller().addNode(QStringLiteral("math.random"), 5300, 5000);
        const QString c = controller().addNode(QStringLiteral("math.random"), 5000, 5200);
        controller().commit();
        showAtFullSize(a);
        const QPointF panBefore(canvas()->property("panX").toDouble(), canvas()->property("panY").toDouble());

        drag(onScreen({4980, 4980}), onScreen({5310, 5010}), Qt::LeftButton, {}, [&] {
            QQuickItem *box = named(m_view->contentItem(), QStringLiteral("nodeSelectionBox"));
            QVERIFY(box && box->isVisible());
        });
        QCOMPARE(sorted(controller().selection()), sorted({a, b}));
        QCOMPARE(QPointF(canvas()->property("panX").toDouble(), canvas()->property("panY").toDouble()), panBefore);

        drag(onScreen({5290, 4980}), onScreen({5310, 5010}), Qt::LeftButton, Qt::ControlModifier);
        QCOMPARE(controller().selection(), QStringList{a});
        drag(onScreen({4980, 5190}), onScreen({5010, 5210}), Qt::LeftButton, Qt::ShiftModifier);
        QCOMPARE(sorted(controller().selection()), sorted({a, c}));
        QVERIFY(!named(m_view->contentItem(), QStringLiteral("nodeSelectionBox"))->isVisible());
    }

    void middleDragAndSpaceDragPan()
    {
        const QString a = controller().addNode(QStringLiteral("math.random"), 5000, 5000);
        controller().commit();
        showAtFullSize(a);
        const double x = canvas()->property("panX").toDouble();
        drag(onScreen({4900, 4900}), onScreen({4900, 4900}) + QPointF(60, 0), Qt::MiddleButton);
        QCOMPARE(canvas()->property("panX").toDouble(), x + 60);

        QTest::keyPress(m_view.get(), Qt::Key_Space);
        QVERIFY(canvas()->property("spaceHeld").toBool());
        drag(QPointF(20, 20), QPointF(60, 20), Qt::LeftButton);
        QTest::keyRelease(m_view.get(), Qt::Key_Space);
        QVERIFY(!canvas()->property("spaceHeld").toBool());
        QCOMPARE(canvas()->property("panX").toDouble(), x + 100);
        QVERIFY(claims(Qt::Key_Space, Qt::NoModifier));
    }

    void draggingASelectedNodeMovesTheSelection()
    {
        const QString a = controller().addNode(QStringLiteral("math.random"), 5000, 5000);
        const QString b = controller().addNode(QStringLiteral("math.random"), 5300, 5000);
        const QString c = controller().addNode(QStringLiteral("math.random"), 5000, 5400);
        controller().commit();
        showAtFullSize(b);
        controller().setSelection({a, b});
        const QPoint grab = onScreen({5078, 5015}).toPoint();
        QTest::mousePress(m_view.get(), Qt::LeftButton, {}, grab);
        QTest::mouseMove(m_view.get(), grab + QPoint(0, 6));
        for (int i = 1; i <= 4; ++i)
            QTest::mouseMove(m_view.get(), grab + QPoint(0, 6) + QPoint(10 * i, 15 * i));
        QTRY_VERIFY(!canvas()->property("dragBy").isNull());
        QTest::mouseRelease(m_view.get(), Qt::LeftButton, {}, grab + QPoint(40, 66));
        QTRY_COMPARE(positionOf(a), QPointF(5040, 5060));
        QCOMPARE(positionOf(b), QPointF(5340, 5060));
        QCOMPARE(positionOf(c), QPointF(5000, 5400));
        QCOMPARE(sorted(controller().selection()), sorted({a, b}));

        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, onScreen({5118, 5075}).toPoint());
        QCOMPARE(controller().selection(), QStringList{a});

        controller().setSelection({a, c});
        press(Qt::Key_Right, Qt::ControlModifier);
        QTRY_COMPARE(positionOf(a), QPointF(5060, 5060));
        QCOMPARE(positionOf(c), QPointF(5020, 5400));
    }

    void copyPasteAtThePointerAndDuplicate()
    {
        QString from, to;
        wireTwoNodes(from, to);
        QGuiApplication::clipboard()->setText(QStringLiteral("plain text"));
        QVERIFY(!claims(Qt::Key_V, Qt::ControlModifier));
        controller().setSelection({});
        QVERIFY(!claims(Qt::Key_C, Qt::ControlModifier));

        controller().setSelection({from, to});
        QVERIFY(claims(Qt::Key_C, Qt::ControlModifier));
        press(Qt::Key_C, Qt::ControlModifier);
        QTRY_VERIFY(controller().canPaste());
        QVERIFY(claims(Qt::Key_V, Qt::ControlModifier));

        const QPoint pointer = onScreen({5300, 5250}).toPoint();
        QTest::mouseMove(m_view.get(), pointer);
        QTRY_VERIFY(near(pastePoint(), pointer));
        press(Qt::Key_V, Qt::ControlModifier);
        const QStringList pasted{from + "_2", to + "_2"};
        QTRY_COMPARE(controller().selection(), pasted);
        QVERIFY(near(positionOf(pasted[0]), {5300, 5250}));
        QCOMPARE(positionOf(pasted[1]) - positionOf(pasted[0]), QPointF(500, 0));
        QCOMPARE(wireInto(pasted[1], QStringLiteral("a")).value(QStringLiteral("fromNode")).toString(), pasted[0]);

        press(Qt::Key_D, Qt::ControlModifier);
        QTRY_COMPARE(controller().selection(), (QStringList{from + "_3", to + "_3"}));
        QCOMPARE(positionOf(from + "_3"), positionOf(pasted[0]) + QPointF(20, 20));

        press(Qt::Key_X, Qt::ControlModifier);
        QTRY_COMPARE(positionOf(from + "_3"), QPointF(-1, -1));
    }

    void theNodeAndCanvasMenusCopyAndPaste()
    {
        QString from, to;
        wireTwoNodes(from, to);
        controller().setSelection({to});
        QTest::mouseClick(m_view.get(), Qt::RightButton, {}, onScreen(positionOf(to) + QPointF(78, 15)).toPoint());
        QObject *nodeMenu = popup(QStringLiteral("nodeMenu"));
        QTRY_VERIFY(nodeMenu->property("visible").toBool());
        QVERIFY(QMetaObject::invokeMethod(popup(QStringLiteral("nodeMenuCopy")), "triggered"));
        QTRY_VERIFY(controller().canPaste());
        QMetaObject::invokeMethod(nodeMenu, "close");

        const QPointF empty = onScreen({5250, 5250});
        QTest::mouseClick(m_view.get(), Qt::RightButton, {}, empty.toPoint());
        QObject *canvasMenu = popup(QStringLiteral("nodeCanvasMenu"));
        QTRY_VERIFY(canvasMenu->property("visible").toBool());
        QObject *paste = popup(QStringLiteral("nodeCanvasMenuPaste"));
        QVERIFY(paste->property("enabled").toBool());
        QVERIFY(QMetaObject::invokeMethod(paste, "triggered"));
        QTRY_COMPARE(controller().selection(), QStringList{to + "_2"});
        QVERIFY(near(positionOf(to + "_2"), {5250, 5250}));
    }

    void theHeaderZoomsAndTheMinimapPans()
    {
        const QString a = controller().addNode(QStringLiteral("math.random"), 5000, 5000);
        controller().addNode(QStringLiteral("math.random"), 6000, 5600);
        controller().commit();
        showAtFullSize(a);
        QCOMPARE(popup(QStringLiteral("nodeGraphZoomIn"))->property("iconRole").toString(), QStringLiteral("zoom-in"));
        QCOMPARE(popup(QStringLiteral("nodeGraphZoomOut"))->property("iconRole").toString(), QStringLiteral("zoom-out"));
        QVERIFY(popup(QStringLiteral("nodeGraphZoomIn"))->property("tip").toString().startsWith(QStringLiteral("Zoom in")));
        QVERIFY(QMetaObject::invokeMethod(popup(QStringLiteral("nodeGraphZoomIn")), "clicked"));
        QCOMPARE(canvas()->property("zoom").toDouble(), 1.25);
        QVERIFY(QMetaObject::invokeMethod(popup(QStringLiteral("nodeGraphZoomOut")), "clicked"));
        QVERIFY(QMetaObject::invokeMethod(popup(QStringLiteral("nodeGraphZoomOut")), "clicked"));
        QCOMPARE(canvas()->property("zoom").toDouble(), 0.8);
        QCOMPARE(popup(QStringLiteral("nodeGraphZoom"))->property("text").toString(), QStringLiteral("80 %"));
        QVERIFY(QMetaObject::invokeMethod(popup(QStringLiteral("nodeGraphZoom")), "clicked"));
        QCOMPARE(canvas()->property("zoom").toDouble(), 1.0);

        auto *minimap = qobject_cast<QQuickItem *>(popup(QStringLiteral("nodeMinimap")));
        QVERIFY(minimap);
        QVERIFY(!minimap->isVisible());
        canvas()->setProperty("minimapShown", true);
        QTRY_VERIFY(minimap->isVisible());
        QCOMPARE(minimap->size(), QSizeF(180, 120));
        const QPointF inside = minimap->mapToScene(QPointF(150, 90));
        const QPointF offset = minimap->property("offset").toPointF();
        const double factor = minimap->property("factor").toDouble();
        const QPointF world((150 - offset.x()) / factor, (90 - offset.y()) / factor);
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, inside.toPoint());
        QTRY_VERIFY(QLineF(onScreen(world), QPointF(keyTarget()->width() / 2, keyTarget()->height() / 2)).length() < 2);
    }

    void cardsGrowInGridStepsToFitTheirLongestRow()
    {
        const QString n = controller().addNode(QStringLiteral("values.text"), 5000, 5000);
        controller().commit();
        showCanvas();
        const auto width = [&] {
            QQuickItem *card = named(m_view->contentItem(), QStringLiteral("node_") + n);
            return card ? card->width() : -1.0;
        };
        QCOMPARE(width(), 180.0);
        controller().setField(n, QStringLiteral("value"), QStringLiteral("a long enough value to need more room"));
        controller().commit();
        QTRY_VERIFY(width() > 180.0);
        QVERIFY(width() <= 260.0);
        QCOMPARE(std::fmod(width(), 20.0), 0.0);
        controller().setField(n, QStringLiteral("value"), QString(400, QLatin1Char('w')));
        controller().commit();
        QTRY_COMPARE(width(), 260.0);
        QVariant node, port;
        QVERIFY(QMetaObject::invokeMethod(canvas(), "nodeById", Q_RETURN_ARG(QVariant, node), Q_ARG(QVariant, n)));
        QVERIFY(QMetaObject::invokeMethod(canvas(), "outputPoint", Q_RETURN_ARG(QVariant, port), Q_ARG(QVariant, node),
                                          Q_ARG(QVariant, QStringLiteral("value"))));
        QCOMPARE(port.toPointF().x(), 5000.0 + 260.0);
    }

    void noPresetsCardsOverlapOnceLaidOut()
    {
        showCanvas();
        for (int preset = 0; controller().addPreset(preset); ++preset) {
            QList<QRectF> cards;
            for (const QVariant &node : controller().nodes()) {
                const QString id = node.toMap().value(QStringLiteral("id")).toString();
                QQuickItem *card = nullptr;
                QTRY_VERIFY((card = named(m_view->contentItem(), QStringLiteral("node_") + id)));
                cards << QRectF(card->x(), card->y(), card->width(), card->height());
            }
            for (qsizetype a = 0; a < cards.size(); ++a)
                for (qsizetype b = a + 1; b < cards.size(); ++b)
                    QVERIFY2(!cards[a].intersects(cards[b]), qPrintable(QStringLiteral("preset %1, cards %2 and %3").arg(preset).arg(a).arg(b)));
        }
    }

    void theTrustBarDimsTheCanvasAndItsDetailsNameTheLuaNodes()
    {
        TemplateEditorController templates;
        templates.setSessionSource([this] { return &*m_session; });
        controller().shareTrustWith(&templates);
        QString opened;
        controller().setUrlOpener([&](const QUrl &url) {
            opened = url.fragment();
            return true;
        });
        const QString lua = controller().addNode(QStringLiteral("lua.code"), 5000, 5000);
        controller().commit();
        showCanvas();
        auto *bar = qobject_cast<QQuickItem *>(popup(QStringLiteral("nodeTrustBar")));
        auto *dim = qobject_cast<QQuickItem *>(popup(QStringLiteral("nodeCanvasDim")));
        QVERIFY(bar && dim);
        QTRY_VERIFY(bar->isVisible());
        QCOMPARE(bar->height(), 34.0);
        QVERIFY(dim->isVisible());
        QCOMPARE(keyTarget()->y(), 34.0);

        QVERIFY(QMetaObject::invokeMethod(popup(QStringLiteral("luaTrustDetails")), "clicked"));
        auto *details = popup(QStringLiteral("luaTrustDetailsPopover"));
        QTRY_VERIFY(details->property("visible").toBool());
        QCOMPARE(popup(QStringLiteral("luaTrustAsking"))->property("text").toString(),
                 QStringLiteral("In this graph, Lua code runs in the node “%1”.").arg(lua));
        QVERIFY(QMetaObject::invokeMethod(popup(QStringLiteral("luaTrustGuide")), "clicked"));
        QCOMPARE(opened, QStringLiteral("lua-trust"));
        QTRY_VERIFY(!details->property("visible").toBool());

        QVERIFY(QMetaObject::invokeMethod(popup(QStringLiteral("luaTrustPreview")), "clicked"));
        QVERIFY(templates.trusted());
        QTRY_VERIFY(!bar->isVisible());
        QVERIFY(!dim->isVisible());
        QCOMPARE(keyTarget()->y(), 0.0);
    }

    void bBypassesTheSelectionAndTheCardShowsIt()
    {
        QString from, to;
        wireTwoNodes(from, to);
        controller().setSelection({});
        QVERIFY(!claims(Qt::Key_B, Qt::NoModifier));
        controller().setSelection({to});
        QVERIFY(claims(Qt::Key_B, Qt::NoModifier));
        const QString card = QStringLiteral("node_") + to, chip = QStringLiteral("nodeBypassed_") + to,
                      edge = QStringLiteral("nodeBypassEdge_") + to;
        QVERIFY(item(card) && item(chip) && item(edge));
        QVERIFY(!item(chip)->isVisible());
        const double plainWidth = item(card)->width();

        press(Qt::Key_B);
        QTRY_VERIFY(flagOf(to, QStringLiteral("bypass")));
        QVERIFY(!flagOf(from, QStringLiteral("bypass")));
        const QString rows = QStringLiteral("nodeRows_") + to;
        QTRY_COMPARE(item(rows)->opacity(), 0.5);
        QCOMPARE(item(card)->opacity(), 1.0);
        QCOMPARE(item(chip)->opacity(), 1.0);
        QVERIFY(item(chip)->isVisible());
        QCOMPARE(item(chip)->childItems().front()->property("text").toString(), QStringLiteral("Bypassed"));
        QVERIFY(item(card)->width() >= plainWidth);
        QVERIFY(!item(edge)->isVisible());
        QCOMPARE(item(QStringLiteral("nodeEdge_") + to)->opacity(), 1.0);
        QCOMPARE(item(QStringLiteral("nodeEdge_") + to)->property("border").value<QObject *>()->property("width").toInt(), 2);
        controller().setSelection({});
        QTRY_VERIFY(item(edge)->isVisible());
        QCOMPARE(item(edge)->property("edge").value<QColor>(), ui::theme::current().roles.muted);

        controller().setSelection({from, to});
        press(Qt::Key_B);
        QTRY_VERIFY(flagOf(from, QStringLiteral("bypass")));
        QVERIFY(flagOf(to, QStringLiteral("bypass")));
        press(Qt::Key_B);
        QTRY_VERIFY(!flagOf(from, QStringLiteral("bypass")));
        QVERIFY(!flagOf(to, QStringLiteral("bypass")));
        QTRY_COMPARE(item(rows)->opacity(), 1.0);

        controller().setEditable(false);
        QVERIFY(!claims(Qt::Key_B, Qt::NoModifier));
        QVERIFY(!claims(Qt::Key_H, Qt::NoModifier));
    }

    void hCollapsesACardToItsTitleRowWithOnePortEachSide()
    {
        QString from, to;
        wireTwoNodes(from, to);
        const QString card = QStringLiteral("node_") + to;
        const double open = item(card)->height();
        controller().setSelection({to});
        press(Qt::Key_H);
        QTRY_VERIFY(flagOf(to, QStringLiteral("collapsed")));
        QTRY_COMPARE(item(card)->height(), 26.0);
        QVERIFY(open > 26.0);
        QVERIFY(item(QStringLiteral("nodeCollapsedInput_") + to)->isVisible());
        QVERIFY(item(QStringLiteral("nodeCollapsedOutput_") + to)->isVisible());
        QVERIFY(!item(QStringLiteral("nodeCollapsedInput_") + from)->isVisible());
        QCOMPARE(endsOf(wireInto(to, QStringLiteral("a"))).value(QStringLiteral("b")).toPointF(), positionOf(to) + QPointF(0, 13));

        press(Qt::Key_H);
        QTRY_VERIFY(!flagOf(to, QStringLiteral("collapsed")));
        QTRY_COMPARE(item(card)->height(), open);
        QVERIFY(!item(QStringLiteral("nodeCollapsedInput_") + to)->isVisible());
    }

    void theNodeMenuBypassAndCollapseRowsAreChecked()
    {
        QString from, to;
        wireTwoNodes(from, to);
        controller().setSelection({to});
        QTest::mouseClick(m_view.get(), Qt::RightButton, {}, onScreen(positionOf(to) + QPointF(78, 15)).toPoint());
        QObject *menu = popup(QStringLiteral("nodeMenu"));
        QTRY_VERIFY(menu->property("visible").toBool());
        QObject *bypass = popup(QStringLiteral("nodeMenuBypass"));
        QObject *collapse = popup(QStringLiteral("nodeMenuCollapse"));
        QVERIFY(bypass && collapse);
        QVERIFY(bypass->property("checkable").toBool());
        QVERIFY(!bypass->property("checked").toBool());
        QVERIFY(QMetaObject::invokeMethod(bypass, "triggered"));
        QTRY_VERIFY(flagOf(to, QStringLiteral("bypass")));
        QTRY_VERIFY(bypass->property("checked").toBool());
        QVERIFY(QMetaObject::invokeMethod(collapse, "triggered"));
        QTRY_VERIFY(flagOf(to, QStringLiteral("collapsed")));
        QTRY_VERIFY(collapse->property("checked").toBool());
        QVERIFY(QMetaObject::invokeMethod(bypass, "triggered"));
        QTRY_VERIFY(!flagOf(to, QStringLiteral("bypass")));
        QTRY_VERIFY(!bypass->property("checked").toBool());
    }

    void ctrlJPutsTheSelectionInAFrameAndWithNothingChosenAddsOne()
    {
        QString from, to;
        wireTwoNodes(from, to);
        controller().setSelection({from, to});
        QVERIFY(claims(Qt::Key_J, Qt::ControlModifier));
        press(Qt::Key_J, Qt::ControlModifier);
        QTRY_COMPARE(controller().frames().size(), qsizetype(1));
        const QRectF wrapped = frameAt(0);
        QCOMPARE(wrapped.topLeft(), QPointF(4500 - 20, 5000 - 20 - 24));
        QCOMPARE(wrapped.right(), 5000 + item(QStringLiteral("node_") + to)->width() + 20);
        QCOMPARE(wrapped.bottom(), 5000 + item(QStringLiteral("node_") + to)->height() + 20);
        QCOMPARE(controller().frames().front().toMap().value(QStringLiteral("title")).toString(), QStringLiteral("Frame"));
        QCOMPARE(sorted(controller().nodesInFrame(0)), sorted({from, to}));
        QTRY_VERIFY(item(QStringLiteral("nodeFrame_0")) && item(QStringLiteral("nodeFrame_0"))->isVisible());

        controller().setSelection({});
        const QPoint pointer = onScreen({5240, 5200}).toPoint();
        QTest::mouseMove(m_view.get(), pointer);
        QTRY_VERIFY(near(pastePoint(), pointer));
        press(Qt::Key_J, Qt::ControlModifier);
        QTRY_COMPARE(controller().frames().size(), qsizetype(2));
        QCOMPARE(frameAt(1), QRectF(5240, 5200, 240, 160));
        QVERIFY(controller().nodesInFrame(1).isEmpty());

        controller().setEditable(false);
        QVERIFY(!claims(Qt::Key_J, Qt::ControlModifier));
    }

    void aFramesTitleDragsItWithItsNodesItsEdgesResizeItAndDeleteKeepsTheNodes()
    {
        QString from, to;
        wireTwoNodes(from, to);
        controller().addFrame(4480, 4940, 800, 300, QStringLiteral("Intro"));
        canvas()->setProperty("zoom", 0.5);
        canvas()->setProperty("panX", 400 - 4880 * 0.5);
        canvas()->setProperty("panY", 300 - 5090 * 0.5);
        QTRY_VERIFY(item(QStringLiteral("nodeFrameGrip_0")));
        const QPointF a = positionOf(from), b = positionOf(to);

        const QPointF grip = sceneOf(QStringLiteral("nodeFrameGrip_0"), {60, 12});
        drag(grip, grip + QPointF(50, 20), Qt::LeftButton);
        QTRY_COMPARE(frameAt(0).topLeft(), QPointF(4580, 4980));
        QCOMPARE(positionOf(from), a + QPointF(100, 40));
        QCOMPARE(positionOf(to), b + QPointF(100, 40));
        QCOMPARE(canvas()->property("selectedFrame").toInt(), 0);

        const QPointF right = sceneOf(QStringLiteral("nodeFrameEdge_0_right"), {4, 150});
        drag(right, right + QPointF(30, 0), Qt::LeftButton);
        QTRY_COMPARE(frameAt(0).width(), 860.0);
        const QPointF corner = sceneOf(QStringLiteral("nodeFrameEdge_0_corner"), {6, 6});
        drag(corner, corner - QPointF(400, 300), Qt::LeftButton);
        QTRY_COMPARE(frameAt(0).size(), QSizeF(80, 60));

        QTest::mouseDClick(m_view.get(), Qt::LeftButton, {}, sceneOf(QStringLiteral("nodeFrameGrip_0"), {20, 12}).toPoint());
        QQuickItem *field = nullptr;
        QTRY_VERIFY((field = item(QStringLiteral("nodeFrameRenameField"))) && field->hasActiveFocus());
        field->setProperty("text", QStringLiteral("Chorus"));
        press(Qt::Key_Return);
        QTRY_COMPARE(controller().frames().front().toMap().value(QStringLiteral("title")).toString(), QStringLiteral("Chorus"));
        QTRY_VERIFY(keyTarget()->hasActiveFocus());

        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, sceneOf(QStringLiteral("nodeFrameGrip_0"), {20, 12}).toPoint());
        QTRY_COMPARE(canvas()->property("selectedFrame").toInt(), 0);
        press(Qt::Key_Delete);
        QTRY_VERIFY(controller().frames().isEmpty());
        QVERIFY(positionOf(from) != QPointF(-1, -1));
        QVERIFY(positionOf(to) != QPointF(-1, -1));
    }

    void theMenusPutInAFrameAddAFrameAndDeleteIt()
    {
        QString from, to;
        wireTwoNodes(from, to);
        controller().setSelection({to});
        QTest::mouseClick(m_view.get(), Qt::RightButton, {}, onScreen(positionOf(to) + QPointF(78, 15)).toPoint());
        QTRY_VERIFY(popup(QStringLiteral("nodeMenu"))->property("visible").toBool());
        QVERIFY(QMetaObject::invokeMethod(popup(QStringLiteral("nodeMenuFrame")), "triggered"));
        QTRY_COMPARE(controller().frames().size(), qsizetype(1));
        QCOMPARE(controller().nodesInFrame(0), QStringList{to});
        QMetaObject::invokeMethod(popup(QStringLiteral("nodeMenu")), "close");
        QTRY_VERIFY(!popup(QStringLiteral("nodeMenu"))->property("visible").toBool());

        controller().setSelection({});
        QTest::mouseClick(m_view.get(), Qt::RightButton, {}, onScreen({5240, 5200}).toPoint());
        QTRY_VERIFY(popup(QStringLiteral("nodeCanvasMenu"))->property("visible").toBool());
        QVERIFY(QMetaObject::invokeMethod(popup(QStringLiteral("nodeCanvasMenuFrame")), "triggered"));
        QTRY_COMPARE(controller().frames().size(), qsizetype(2));
        QCOMPARE(frameAt(1).topLeft(), QPointF(5240, 5200));
        QMetaObject::invokeMethod(popup(QStringLiteral("nodeCanvasMenu")), "close");
        QTRY_VERIFY(!popup(QStringLiteral("nodeCanvasMenu"))->property("visible").toBool());

        QTRY_VERIFY(item(QStringLiteral("nodeFrameGrip_1")));
        QTest::mouseClick(m_view.get(), Qt::RightButton, {}, sceneOf(QStringLiteral("nodeFrameGrip_1"), {30, 12}).toPoint());
        QObject *frameMenu = popup(QStringLiteral("nodeFrameMenu"));
        QTRY_VERIFY(frameMenu->property("visible").toBool());
        QVERIFY(QMetaObject::invokeMethod(popup(QStringLiteral("nodeFrameMenuDelete")), "triggered"));
        QTRY_COMPARE(controller().frames().size(), qsizetype(1));
        QCOMPARE(controller().nodesInFrame(0), QStringList{to});
        QMetaObject::invokeMethod(frameMenu, "close");
        QTRY_VERIFY(!frameMenu->property("visible").toBool());

        keyTarget()->forceActiveFocus();
        QVERIFY(QMetaObject::invokeMethod(canvas(), "selectFrame", Q_ARG(QVariant, 0)));
        press(Qt::Key_Menu);
        QTRY_VERIFY(frameMenu->property("visible").toBool());
    }

    void aDoubleClickOnAWireAddsAReroutePointThatDragsAndDeletes()
    {
        QString from, to;
        wireTwoNodes(from, to);
        const QPointF onWire = alongWire(wireInto(to, QStringLiteral("a")), 0.25);
        QTest::mouseDClick(m_view.get(), Qt::LeftButton, {}, onWire.toPoint());
        QTRY_COMPARE(viaOf(to, QStringLiteral("a")).size(), qsizetype(1));
        const QString dotName = QStringLiteral("nodeReroute_%1_a_0").arg(to);
        QQuickItem *dot = nullptr;
        QTRY_VERIFY((dot = item(dotName)));
        QCOMPARE(dot->width(), 6.0);
        const QColor core = dot->property("color").value<QColor>();
        QVariant middle;
        QVERIFY(QMetaObject::invokeMethod(canvas(), "wireMiddle", Q_RETURN_ARG(QVariant, middle),
                                          Q_ARG(QVariant, wireInto(to, QStringLiteral("a")))));
        QVERIFY(QLineF(middle.toPointF(), sceneOf(dotName, {3, 3})).length() > 11);

        const QPointF at = sceneOf(dotName, {3, 3});
        drag(at, at + QPointF(0, 80), Qt::LeftButton);
        QTRY_VERIFY(near(onScreen(viaOf(to, QStringLiteral("a")).front()), at + QPointF(0, 80)));
        controller().commit();
        QTRY_COMPARE(item(dotName)->width(), 10.0);
        QCOMPARE(item(dotName)->property("border").value<QObject *>()->property("width").toInt(), 2);
        QCOMPARE(item(dotName)->property("color").value<QColor>(), core);
        QVariant hit;
        QVERIFY(QMetaObject::invokeMethod(canvas(), "wireAt", Q_RETURN_ARG(QVariant, hit),
                                          Q_ARG(QVariant, viaOf(to, QStringLiteral("a")).front()), Q_ARG(QVariant, QString())));
        QCOMPARE(hit.toMap().value(QStringLiteral("toNode")).toString(), to);

        const QPointF end = endsOf(wireInto(to, QStringLiteral("a"))).value(QStringLiteral("b")).toPointF();
        const QPointF secondLeg = onScreen((viaOf(to, QStringLiteral("a")).front() + end) / 2);
        QVERIFY(QMetaObject::invokeMethod(popup(QStringLiteral("nodeCanvasMenus")), "openWire",
                                          Q_ARG(QVariant, wireInto(to, QStringLiteral("a"))), Q_ARG(QVariant, secondLeg)));
        QTRY_VERIFY(popup(QStringLiteral("nodeWireMenu"))->property("visible").toBool());
        QVERIFY(QMetaObject::invokeMethod(popup(QStringLiteral("nodeWireMenuReroute")), "triggered"));
        QTRY_COMPARE(viaOf(to, QStringLiteral("a")).size(), qsizetype(2));
        QVERIFY(near(onScreen(viaOf(to, QStringLiteral("a"))[1]), secondLeg));
        QMetaObject::invokeMethod(popup(QStringLiteral("nodeWireMenu")), "close");
        QTRY_VERIFY(!popup(QStringLiteral("nodeWireMenu"))->property("visible").toBool());

        keyTarget()->forceActiveFocus();
        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, sceneOf(dotName, {3, 3}).toPoint());
        QTRY_VERIFY(item(dotName)->width() > 6.0);
        QTest::mouseDClick(m_view.get(), Qt::LeftButton, {}, sceneOf(dotName, {3, 3}).toPoint());
        QCOMPARE(viaOf(to, QStringLiteral("a")).size(), qsizetype(2));
        QTRY_VERIFY(item(dotName)->width() > 6.0);
        press(Qt::Key_Delete);
        QTRY_COMPARE(viaOf(to, QStringLiteral("a")).size(), qsizetype(1));
        QVERIFY(!wireInto(to, QStringLiteral("a")).isEmpty());
    }

    void showOnTheNodeEditsAnInputOnTheCard()
    {
        QString from, to;
        wireTwoNodes(from, to);
        const QString row = QStringLiteral("nodeInput_%1_b").arg(to);
        const QString shownName = QStringLiteral("nodeShown_%1_b").arg(to);
        const qreal height = item(QStringLiteral("node_") + to)->height();
        QTest::mouseClick(m_view.get(), Qt::RightButton, {}, sceneOf(row, {40, 11}).toPoint());
        QObject *portMenu = popup(QStringLiteral("nodePortMenu"));
        QTRY_VERIFY(portMenu->property("visible").toBool());
        QVERIFY(!popup(QStringLiteral("nodeCanvasMenu"))->property("visible").toBool());
        QObject *show = popup(QStringLiteral("nodePortMenuShow"));
        QVERIFY(show->property("visible").toBool());
        QVERIFY(show->property("checkable").toBool());
        QVERIFY(!show->property("checked").toBool());
        QVERIFY(QMetaObject::invokeMethod(show, "triggered"));
        QTRY_VERIFY(inputOf(to, QStringLiteral("b")).value(QStringLiteral("shown")).toBool());
        QMetaObject::invokeMethod(portMenu, "close");
        QTRY_VERIFY(!portMenu->property("visible").toBool());

        QTRY_VERIFY(item(shownName) && item(shownName)->property("item").value<QQuickItem *>());
        QVERIFY(!item(QStringLiteral("nodeConstant_%1_b").arg(to))->isVisible());
        QCOMPARE(item(QStringLiteral("node_") + to)->height(), height);
        const auto shownEditor = [&] { return item(shownName)->property("item").value<QQuickItem *>(); };
        QVERIFY(shownEditor()->height() <= 22);
        QQuickItem *value = named(shownEditor(), QStringLiteral("nodeFieldValue_b"));
        QVERIFY(value && value->isEnabled());
        QVERIFY(QMetaObject::invokeMethod(value, "typed", Q_ARG(QString, QStringLiteral("5"))));
        QTRY_COMPARE(inputOf(to, QStringLiteral("b")).value(QStringLiteral("constant")).toString(), QStringLiteral("5"));
        controller().commit();
        QTRY_VERIFY(shownEditor());
        auto *editor = shownEditor();
        value = named(editor, QStringLiteral("nodeFieldValue_b"));
        QVERIFY(value);
        QVERIFY(QMetaObject::invokeMethod(value, "typed", Q_ARG(QString, QStringLiteral("many"))));
        QTRY_VERIFY(!editor->property("refusal").toString().isEmpty());
        QVERIFY(value->property("refused").toBool());
        QCOMPARE(value->property("refusedEdgeWidth").toInt(), 2);
        QCOMPARE(inputOf(to, QStringLiteral("b")).value(QStringLiteral("constant")).toString(), QStringLiteral("5"));
        const QString refusal = editor->property("refusal").toString();
        QTest::mouseMove(m_view.get(), sceneOf(QStringLiteral("node_") + to, {10, 5}).toPoint());
        QTRY_VERIFY(!editor->property("tipShown").toBool());
        value->forceActiveFocus();
        QTRY_VERIFY(editor->property("tipShown").toBool());
        QTRY_VERIFY(showsText(refusal));
        QAccessibleInterface *spoken = QAccessible::queryAccessibleInterface(value);
        QVERIFY(spoken);
        QVERIFY(spoken->text(QAccessible::Description).contains(refusal));
        item(QStringLiteral("nodeCanvas"))->forceActiveFocus();
        QTRY_VERIFY(!shownEditor()->property("tipShown").toBool());
        QVERIFY(value->property("refused").toBool());
        value->forceActiveFocus();
        QTest::keyClick(m_view.get(), Qt::Key_Escape);
        QVERIFY(!value->property("refused").toBool());
        QVERIFY(QMetaObject::invokeMethod(value, "typed", Q_ARG(QString, QStringLiteral("many"))));
        QVERIFY(value->property("refused").toBool());
        QVERIFY(QMetaObject::invokeMethod(value, "typed", Q_ARG(QString, QStringLiteral("7"))));
        QVERIFY(!value->property("refused").toBool());
        QTRY_COMPARE(inputOf(to, QStringLiteral("b")).value(QStringLiteral("constant")).toString(), QStringLiteral("7"));
        controller().commit();
        item(QStringLiteral("nodeCanvas"))->forceActiveFocus();

        controller().setShown(to, QStringLiteral("a"), true);
        QTRY_VERIFY(inputOf(to, QStringLiteral("a")).value(QStringLiteral("shown")).toBool());
        QVERIFY(!item(QStringLiteral("nodeShown_%1_a").arg(to))->property("item").value<QQuickItem *>());

        controller().setEditable(false);
        QTRY_VERIFY(!named(item(shownName)->property("item").value<QQuickItem *>(), QStringLiteral("nodeFieldValue_b"))->isEnabled());
        controller().setEditable(true);

        QTest::mouseClick(m_view.get(), Qt::RightButton, {}, sceneOf(QStringLiteral("nodeInput_%1_b").arg(to), {10, 11}).toPoint());
        QTRY_VERIFY(portMenu->property("visible").toBool());
        QVERIFY(popup(QStringLiteral("nodePortMenuShow"))->property("checked").toBool());
        QVERIFY(QMetaObject::invokeMethod(popup(QStringLiteral("nodePortMenuShow")), "triggered"));
        QTRY_VERIFY(!inputOf(to, QStringLiteral("b")).value(QStringLiteral("shown")).toBool());
        QTRY_VERIFY(!item(shownName)->property("item").value<QQuickItem *>());
        QVERIFY(item(QStringLiteral("nodeConstant_%1_b").arg(to))->isVisible());
        QMetaObject::invokeMethod(portMenu, "close");

        QTest::mouseClick(m_view.get(), Qt::RightButton, {}, sceneOf(QStringLiteral("nodeOutput_%1_result").arg(to), {60, 11}).toPoint());
        QTRY_VERIFY(portMenu->property("visible").toBool());
        QVERIFY(!popup(QStringLiteral("nodePortMenuShow"))->property("visible").toBool());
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

    void buildCanvasWiringAllowsPieceTimeIntoTagsAndRefusesLoops()
    {
        QVERIFY(controller().newGraph());
        const QString frames = controller().addNode(QStringLiteral("units.frames"), 0, 0);
        const QString build = controller().addNode(QStringLiteral("output.build"), 260, 0);
        const QString tr = controller().addNode(QStringLiteral("tags.transform"), 260, 220);
        const QString rep = controller().addNode(QStringLiteral("units.repeat"), 520, 0);
        const QString tag = controller().addNode(QStringLiteral("tags.tag"), 520, 220);
        QCOMPARE(controller().connectPorts(QStringLiteral("syl"), QStringLiteral("units"), frames, QStringLiteral("units")), QString());
        QCOMPARE(controller().connectPorts(frames, QStringLiteral("units"), build, QStringLiteral("units")), QString());
        QCOMPARE(controller().connectPorts(build, QStringLiteral("units"), rep, QStringLiteral("units")), QString());
        QCOMPARE(controller().connectPorts(rep, QStringLiteral("j"), tag, QStringLiteral("value")), QString());
        controller().commit();
        showCanvas();
        QTRY_VERIFY(item(QStringLiteral("node_") + build));
        QVERIFY(QMetaObject::invokeMethod(canvas(), "fit"));
        QTest::qWait(100);

        const auto portPoint = [&](const QString &node, bool input, const QString &port) {
            QQuickItem *row = item(QStringLiteral("%1_%2_%3").arg(input ? QStringLiteral("nodeInput") : QStringLiteral("nodeOutput"), node, port));
            return row ? row->mapToScene(QPointF(input ? 0.0 : row->width(), row->height() / 2.0)) : QPointF();
        };
        const auto hasWire = [&](const QString &fromNode, const QString &fromPort, const QString &toNode, const QString &toPort) {
            for (const QVariant &v : controller().wires()) {
                const QVariantMap w = v.toMap();
                if (w.value(QStringLiteral("fromNode")).toString() == fromNode
                    && w.value(QStringLiteral("fromPort")).toString() == fromPort
                    && w.value(QStringLiteral("toNode")).toString() == toNode
                    && w.value(QStringLiteral("toPort")).toString() == toPort)
                    return true;
            }
            return false;
        };

        drag(portPoint(build, false, QStringLiteral("piece_start")), portPoint(tr, true, QStringLiteral("t1")), Qt::LeftButton);
        QTRY_VERIFY(hasWire(build, QStringLiteral("piece_start"), tr, QStringLiteral("t1")));
        drag(portPoint(tr, false, QStringLiteral("tags")), portPoint(build, true, QStringLiteral("tags")), Qt::LeftButton);
        QTRY_VERIFY(hasWire(tr, QStringLiteral("tags"), build, QStringLiteral("tags")));

        drag(portPoint(build, false, QStringLiteral("piece_start")), portPoint(frames, true, QStringLiteral("start")), Qt::LeftButton);
        QTRY_VERIFY(!canvas()->property("refusal").toString().isEmpty());
        QVERIFY(!hasWire(build, QStringLiteral("piece_start"), frames, QStringLiteral("start")));

        drag(portPoint(tag, false, QStringLiteral("tags")), portPoint(build, true, QStringLiteral("tags")), Qt::LeftButton);
        QTRY_VERIFY(!canvas()->property("refusal").toString().isEmpty());
        QVERIFY(!hasWire(tag, QStringLiteral("tags"), build, QStringLiteral("tags")));
        QVERIFY(hasWire(tr, QStringLiteral("tags"), build, QStringLiteral("tags")));
    }
};

QTEST_MAIN(NodeCanvasTests)
#include "node_canvas_tests.moc"
