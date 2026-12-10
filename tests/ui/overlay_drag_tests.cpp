#include "hikari/app/application.h"
#include "hikari/application/visual_tools.h"
#include "docking.h"
#include "visual_tools_controller.h"

#include <QFile>
#include <QQmlApplicationEngine>
#include <QQuickItem>
#include <QQuickWindow>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QtQml/qqmlextensionplugin.h>
#include <QtTest>
#include <qpa/qwindowsysteminterface.h>

#include <cmath>
#include <numbers>
#include <string>
#include <vector>

Q_IMPORT_QML_PLUGIN(Hikari_UiPlugin)

using namespace hikari;
using Family = application::visual::Family;

namespace {

QQuickItem *findItem(QQuickItem *from, const QString &name)
{
    if (from->objectName() == name)
        return from;
    for (QQuickItem *child : from->childItems())
        if (QQuickItem *found = findItem(child, name))
            return found;
    return nullptr;
}

}

class OverlayDragTests : public QObject {
    Q_OBJECT

    QTemporaryDir dir;
    app::Application *application = nullptr;
    QQmlApplicationEngine *engine = nullptr;
    QQuickWindow *window = nullptr;

    ui::VisualToolsController &tools() { return application->visualTools(); }
    std::string lineText()
    {
        const auto target = application->workspace().editingTarget();
        const auto *session = target ? application->files().session(*target) : nullptr;
        if (!session)
            return {};
        const auto &text = session->document().lines().front()->text;
        return {text.begin(), text.end()};
    }

    QPointF pictureCentre()
    {
        QQuickItem *overlay = findItem(window->contentItem(), QStringLiteral("visualOverlay"));
        return overlay ? overlay->mapToScene(tools().videoRect().center()) : QPointF();
    }

    void choose(Family family)
    {
        tools().selectFamily(int(family));
        QTRY_COMPARE(tools().activeFamily(), int(family));
    }

    void settle()
    {
        QSignalSpy frames(window, &QQuickWindow::frameSwapped);
        int seen = -1;
        while (seen != frames.count()) {
            seen = int(frames.count());
            QTest::qWait(150);
        }
    }

    // A wobbly path away from the centre, so every sample is a new point.
    static std::vector<QPointF> path(QPointF from, int moves)
    {
        std::vector<QPointF> points;
        for (int i = 1; i <= moves; ++i) {
            const double t = double(i) / moves;
            points.push_back(from + QPointF(60 * t, 25 * std::sin(t * 3 * std::numbers::pi)));
        }
        return points;
    }

    void queue(QPointF at, Qt::MouseButtons buttons, Qt::MouseButton button, QEvent::Type type)
    {
        const QPointF global = at + QPointF(window->mapToGlobal(QPoint(0, 0)));
        QWindowSystemInterface::handleMouseEvent<QWindowSystemInterface::AsynchronousDelivery>(window, at, global, buttons,
                                                                                               button, type);
    }

    // Moves arrive one by one with the GUI thread idle between them, the reference every coalesced drag must match.
    std::string dragOneByOne(QPointF from, const std::vector<QPointF> &points)
    {
        QTest::mouseMove(window, from.toPoint());
        QTest::mousePress(window, Qt::LeftButton, Qt::NoModifier, from.toPoint());
        for (const QPointF &p : points) {
            QTest::mouseMove(window, p.toPoint());
            settle();
        }
        QTest::mouseRelease(window, Qt::LeftButton, Qt::NoModifier, points.back().toPoint());
        settle();
        return lineText();
    }

    void undo()
    {
        QVERIFY(application->editor().undo());
        settle();
    }

private slots:
    void init()
    {
        QVERIFY(dir.isValid());
        app::Application::Options options;
        options.playbackAudio = false;
        application = new app::Application(options);
        engine = new QQmlApplicationEngine;
        ui::attachDocking(*engine);
        engine->setInitialProperties(application->qmlProperties());
        engine->loadFromModule("Hikari.Ui", "Main");
        QVERIFY(!engine->rootObjects().isEmpty());
        window = qobject_cast<QQuickWindow *>(engine->rootObjects().first());
        QVERIFY(window);
        window->requestActivate();
        QVERIFY(QTest::qWaitForWindowExposed(window));
        const QString subtitles = dir.filePath(QStringLiteral("drag.ass"));
        QFile f(subtitles);
        QVERIFY(f.open(QIODevice::WriteOnly | QIODevice::Truncate));
        f.write("[Script Info]\nScriptType: v4.00+\nPlayResX: 320\nPlayResY: 240\n\n"
                "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\an5\\pos(160,120)}sign\n");
        f.close();
        QVERIFY(application->openFile(subtitles));
        application->video().openVideo(QStringLiteral(HIKARI_MEDIA_FIXTURES "/cfr.mkv"));
        QTRY_VERIFY_WITH_TIMEOUT(application->video().session().shownFrame().value_or(-1) >= 0, 20000);
        QTRY_VERIFY(!tools().videoRect().isEmpty());
    }
    void cleanup()
    {
        delete engine;
        delete application;
        engine = nullptr;
        application = nullptr;
    }

    void aBurstOfDragMovesUpdatesTheOverlayAtMostOncePerFrameAndLandsOnTheLastMove()
    {
        choose(Family::Position);
        const QPointF from = pictureCentre();
        const auto points = path(from, 40);
        const std::string reference = dragOneByOne(from, points);
        QVERIFY(reference != "{\\an5\\pos(160,120)}sign");
        undo();

        QTest::mouseMove(window, from.toPoint());
        QTest::mousePress(window, Qt::LeftButton, Qt::NoModifier, from.toPoint());
        settle();
        QSignalSpy updates(&tools(), &ui::VisualToolsController::overlayChanged);
        QSignalSpy frames(window, &QQuickWindow::frameSwapped);
        for (const QPointF &p : points)
            queue(p, Qt::LeftButton, Qt::NoButton, QEvent::MouseMove);
        settle();
        qInfo("%lld overlay updates in %lld frames for %zu moves", static_cast<long long>(updates.count()),
              static_cast<long long>(frames.count()), points.size());
        QVERIFY(updates.count() >= 1);
        QVERIFY2(updates.count() <= frames.count(), "one overlay update per frame at most");
        QTest::mouseRelease(window, Qt::LeftButton, Qt::NoModifier, points.back().toPoint());
        settle();
        QCOMPARE(lineText(), reference);
    }

    void aFreehandStrokeKeepsEveryMoveOfABurst()
    {
        choose(Family::VectorClip);
        QVERIFY(tools().setOption(QStringLiteral("freehand"), 1));
        const QPointF from = pictureCentre();
        const auto points = path(from, 40);
        const std::string reference = dragOneByOne(from, points);
        QVERIFY(reference.find("\\clip(") != std::string::npos);
        undo();
        QVERIFY(tools().setOption(QStringLiteral("freehand"), 1));

        QTest::mouseMove(window, from.toPoint());
        settle();
        queue(from, Qt::LeftButton, Qt::LeftButton, QEvent::MouseButtonPress);
        for (const QPointF &p : points)
            queue(p, Qt::LeftButton, Qt::NoButton, QEvent::MouseMove);
        queue(points.back(), Qt::NoButton, Qt::LeftButton, QEvent::MouseButtonRelease);
        settle();
        QCOMPARE(lineText(), reference);
    }
};

QTEST_MAIN(OverlayDragTests)
#include "overlay_drag_tests.moc"
