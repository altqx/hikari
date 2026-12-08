#include "hikari/app/api_host.h"
#include "hikari/app/application.h"
#include "hikari/app/crash_reports.h"
#include "hikari/app/update_checker.h"
#include "hikari/app/forwarded_launches.h"
#include "hikari/app/hotkeys_controller.h"

#include "docking.h"
#include "fake_font_service.h"
#include "log_controller.h"
#include "qtest_parts.h"
#include "audio_controller.h"
#include "status_bar_controller.h"
#include "video_controller.h"
#include "wiring_warnings.h"
#include "workspace_layout.h"

#include <kddockwidgets/core/DockRegistry.h>

#include <QAccessible>
#include <QDir>
#include <QFile>
#include <QGuiApplication>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QPointer>
#include <QQmlApplicationEngine>
#include <QQmlIncubationController>
#include <QQuickItem>
#include <QQuickWindow>
#include <QScopeGuard>
#include <QScreen>
#include <QSignalSpy>
#include <QTimer>
#include <QTemporaryDir>
#include <QtMath>
#include <QtQuickTest/quicktest.h>
#include <QtTest>

#include <functional>
#include <memory>
#include <optional>
#include <string_view>

using namespace hikari;

namespace {

const char *const kPanels[] = {"videoDock",     "audioDock",      "originalDock",  "editorDock", "gridDock",
                               "referenceDock", "timingDock",     "searchDock",    "automationDock",
                               "spellDock",     "stylesDock",     "templateDock",  "logDock",
                               "postprocessorDock", "qcNotesDock", "reviewDock", "agentDock", "nodeGraphDock",
                               "nodeInspectorDock", "nodeSourcesDock", "explorerDock"};

QString writeSubtitles(const QString &path, const char *text, int width, const char *more = "")
{
    QFile f(path);
    if (!f.open(QIODevice::WriteOnly))
        return {};
    f.write(QStringLiteral("[Script Info]\nScriptType: v4.00+\nPlayResX: %1\nPlayResY: %2\n\n")
                .arg(width)
                .arg(width * 9 / 16)
                .toUtf8());
    const QByteArray style = ",Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n";
    f.write("[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, "
            "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, "
            "Alignment, MarginL, MarginR, MarginV, Encoding\n");
    f.write("Style: Default" + style + "Style: " + text + "Style" + style + "\n[Events]\n");
    f.write("Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n");
    f.write(QByteArray("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,") + text + "\n" + more);
    return path;
}

}

class ShellWindowsTest : public QObject {
    Q_OBJECT
    QTemporaryDir dir;
    std::unique_ptr<app::Application> application;
    std::unique_ptr<QQmlApplicationEngine> engine;
    QPointer<QQuickWindow> second;
    application::DocumentId firstTab;
    application::DocumentId secondTab;

    QQuickWindow *first() const { return qobject_cast<QQuickWindow *>(engine->rootObjects().first()); }
    static QQuickItem *item(QQuickWindow *window, const char *name)
    {
        return window->findChild<QQuickItem *>(QLatin1String(name));
    }
    static QObject *dock(QQuickWindow *window, const char *name) { return window->findChild<QObject *>(QLatin1String(name)); }
    bool holdsItsLayoutMinimum(QQuickWindow *window) const
    {
        auto *docking = engine->singletonInstance<ui::Docking *>("Hikari.Ui", "Docking");
        const QQuickItem *area = item(window, "dockingArea");
        const QSize outside(window->width() - qCeil(area->width()), window->height() - qCeil(area->height()));
        const QSize least = (docking->layoutMinimumSize(area->property("uniqueName").toString()) + outside)
                                .boundedTo(window->screen()->availableGeometry().size());
        return window->minimumSize() == least && window->width() >= least.width() && window->height() >= least.height();
    }
    QVariantList rows(int window) const { return application->windowTabs(window); }
    bool modified(application::DocumentId id) const
    {
        for (const auto &row : application->windowTabs(0) + application->windowTabs(1))
            if (row.toMap().value(QStringLiteral("id")).toULongLong() == id.value)
                return row.toMap().value(QStringLiteral("modified")).toBool();
        return false;
    }
    std::optional<application::DocumentId> target() const { return application->workspace().editingTarget(); }
    static QObject *controller(QQuickWindow *window, const char *name) { return window->property(name).value<QObject *>(); }
    static QString editorText(QQuickWindow *window) { return controller(window, "editor")->property("text").toString(); }
    static QStringList statusFields(QQuickWindow *window)
    {
        return controller(window, "statusBar")->property("fields").toStringList();
    }
    static ui::VideoController *videoOf(QQuickWindow *window)
    {
        return qobject_cast<ui::VideoController *>(controller(window, "video"));
    }
    static ui::AudioController *audioOf(QQuickWindow *window)
    {
        return qobject_cast<ui::AudioController *>(controller(window, "audio"));
    }
    static int shownFrame(QQuickWindow *window) { return videoOf(window)->session().shownFrame().value_or(-1); }
    static QString videoName(QQuickWindow *window)
    {
        return QFileInfo(QString::fromStdString(videoOf(window)->session().path())).fileName();
    }
    static bool ready(QQuickWindow *window)
    {
        const auto &session = videoOf(window)->session();
        return session.state() == application::VideoSession::State::Ready && session.frameCount() > 0;
    }
    void openVideoIn(int window, const char *file, int frame)
    {
        focus(window);
        ui::VideoController *video = videoOf(shellWindow(window));
        QCOMPARE(&application->video(), video);
        video->openVideo(QStringLiteral(HIKARI_MEDIA_FIXTURES "/") + QLatin1String(file));
        QTRY_VERIFY_WITH_TIMEOUT(ready(shellWindow(window)), 30000);
        QVERIFY(video->showFrameAt(frame));
        QTRY_COMPARE_WITH_TIMEOUT(shownFrame(shellWindow(window)), frame, 20000);
    }
    static QVariantList overlay(QQuickWindow *window) { return controller(window, "visualTools")->property("overlay").toList(); }
    QQuickWindow *shellWindow(int window) const { return window == 0 ? first() : second.data(); }
    void focus(int window) { focus(shellWindow(window)); }
    void focus(QQuickWindow *window)
    {
        window->requestActivate();
        QTRY_COMPARE(QGuiApplication::focusWindow(), window);
        QTRY_COMPARE(application->workspace().activeWindow(), shellId(window));
    }
    static QList<QQuickItem *> itemsNamed(QQuickWindow *window, const QString &name)
    {
        QList<QQuickItem *> out;
        std::function<void(QQuickItem *)> walk = [&](QQuickItem *i) {
            if (i->objectName() == name && i->isVisible())
                out << i;
            for (QQuickItem *c : i->childItems())
                walk(c);
        };
        walk(window->contentItem());
        return out;
    }
    static QQuickItem *header(const QString &panel)
    {
        for (QWindow *w : QGuiApplication::topLevelWindows())
            if (auto *qw = qobject_cast<QQuickWindow *>(w); qw && qw->isVisible())
                for (QQuickItem *h : itemsNamed(qw, QStringLiteral("dockHeader")))
                    if (h->property("currentName").toString() == panel)
                        return h;
        return nullptr;
    }
    static QQuickItem *childNamed(QQuickItem *from, const QString &name)
    {
        for (QQuickItem *c : from->childItems()) {
            if (c->objectName() == name)
                return c;
            if (QQuickItem *found = childNamed(c, name))
                return found;
        }
        return nullptr;
    }
    static void sendMouse(QWindow *w, QEvent::Type type, QPoint global, Qt::MouseButtons buttons)
    {
        QCursor::setPos(global);
        const QPointF local = QPointF(global - w->position());
        const Qt::MouseButton button = type == QEvent::MouseMove ? Qt::NoButton : Qt::LeftButton;
        QMouseEvent event(type, local, local, QPointF(global), button, buttons, Qt::NoModifier);
        QCoreApplication::sendEvent(w, &event);
        QCoreApplication::processEvents();
    }
    static bool dragOverGrid(QWindow *floating, QQuickItem *title, QQuickWindow *over)
    {
        QQuickItem *grid = item(over, "gridDock");
        const QPoint start = floating->mapToGlobal(title->mapToScene(QPointF(6, title->height() / 2)).toPoint());
        const QPoint to = over->mapToGlobal(grid->mapToScene(QPointF(grid->width() / 8, grid->height() / 2)).toPoint());
        sendMouse(floating, QEvent::MouseButtonPress, start, Qt::LeftButton);
        for (int i = 1; i <= 4; ++i)
            sendMouse(floating, QEvent::MouseMove, start + QPoint(4 * i, 0), Qt::LeftButton);
        const QPoint from = start + QPoint(16, 0);
        for (int i = 1; i <= 12; ++i)
            sendMouse(floating, QEvent::MouseMove, from + (to - from) * i / 12, Qt::LeftButton);
        const bool highlighted = QTest::qWaitFor([&] { return !itemsNamed(over, QStringLiteral("dockDropHighlight")).isEmpty(); }, 1000);
        sendMouse(floating, QEvent::MouseButtonRelease, to, Qt::NoButton);
        return highlighted;
    }
    static void click(QQuickWindow *window, QQuickItem *on)
    {
        QVERIFY(on);
        QTest::mouseClick(window, Qt::LeftButton, {}, on->mapToScene(QPointF(on->width() / 2, on->height() / 2)).toPoint());
    }
    static void showPanel(QQuickWindow *window, const char *name)
    {
        QObject *panel = dock(window, name);
        QVERIFY2(panel, name);
        QVERIFY(QMetaObject::invokeMethod(window, "showPanel", Q_ARG(QVariant, QVariant::fromValue(panel))));
        QTRY_VERIFY2(panel->property("isOpen").toBool(), name);
    }
    void openToolPanels()
    {
        for (const int window : {0, 1}) {
            focus(window);
            QQuickWindow *shell = shellWindow(window);
            for (const char *name : {"stylesDock", "templateDock", "timingDock", "spellDock"})
                showPanel(shell, name);
            QVERIFY(QMetaObject::invokeMethod(shell, "openFind", Q_ARG(QVariant, false)));
            QTRY_VERIFY(item(shell, "findText"));
            QVERIFY(QMetaObject::invokeMethod(shell, "openKanjiTimer"));
        }
    }
    static QStringList styleRows(QQuickWindow *window)
    {
        QStringList out;
        QQuickItem *tool = item(window, "stylesTool");
        if (!tool)
            return {QStringLiteral("no stylesTool")};
        for (const QVariant &row : tool->property("rows").toList())
            out << row.toMap().value(QStringLiteral("name")).toString() + u':' +
                       QString::number(row.toMap().value(QStringLiteral("lines")).toInt());
        return out;
    }
    void raise(const char *name, int active)
    {
        for (QQuickWindow *window : {first(), second.data()})
            showPanel(window, name);
        focus(active);
    }
    void raiseFind(int active)
    {
        raise("searchDock", active);
        QTest::qWait(300);
        for (QQuickWindow *window : {first(), second.data()})
            item(window, "findText")->setProperty("text", QStringLiteral("i"));
    }
    static QString findCount(QQuickWindow *window) { return item(window, "findCount")->property("text").toString(); }
    static QString shiftedText(QQuickWindow *window)
    {
        const QVariantList shown = item(window, "shiftTimesPanel")->property("plan").toMap().value(QStringLiteral("rows")).toList();
        return shown.isEmpty() ? QString() : shown.first().toMap().value(QStringLiteral("text")).toString();
    }
    static QString misspelling(QQuickWindow *window) { return item(window, "spellMisspell")->property("text").toString(); }
    static QStringList kanjiStyles(QQuickWindow *window) { return controller(window, "kanjiTimer")->property("styles").toStringList(); }
    static int templates(QQuickWindow *window) { return controller(window, "templateEditor")->property("templateCount").toInt(); }
    static QStringList toastTitles(QQuickWindow *window)
    {
        QStringList titles;
        for (const QVariant &entry : item(window, "toastStack")->property("entries").toList())
            titles << entry.toMap().value(QStringLiteral("title")).toString();
        return titles;
    }
    void loadFirstWindow()
    {
        engine = std::make_unique<QQmlApplicationEngine>();
        QVERIFY(ui::attachDocking(*engine));
        engine->setInitialProperties(application->qmlProperties());
        engine->loadFromModule("Hikari.Ui", "Main");
        QVERIFY(!engine->rootObjects().isEmpty());
        QVERIFY(QMetaObject::invokeMethod(engine->rootObjects().first(), "buildMenus"));
        QVERIFY(QMetaObject::invokeMethod(engine->rootObjects().first(), "buildPanelBodies"));
        QVERIFY(QTest::qWaitForWindowExposed(first()));
        QTRY_VERIFY(first()->property("arrangementSettled").toBool());
    }
    static int shellId(QQuickWindow *window) { return window->property("shellWindow").toInt(); }
    QStringList titles(int window) const
    {
        QStringList out;
        for (const QVariant &row : application->windowTabs(window))
            out << row.toMap().value(QStringLiteral("title")).toString() +
                       (row.toMap().value(QStringLiteral("current")).toBool() ? u"*" : u"");
        return out;
    }
    QQuickWindow *otherShellWindow(QWindow *besides) const
    {
        for (QWindow *w : QGuiApplication::topLevelWindows())
            if (auto *shell = qobject_cast<QQuickWindow *>(w); shell && shell != besides && shell->isVisible() && shellId(shell) > 0)
                return shell;
        return nullptr;
    }
    QJsonObject saveSession(const QString &file)
    {
        if (application->saveSessionTo(QUrl::fromLocalFile(file)) != QString())
            return {};
        QFile f(file);
        return f.open(QIODevice::ReadOnly) ? QJsonDocument::fromJson(f.readAll()).object() : QJsonObject();
    }
    static void writeJson(const QString &file, const QJsonObject &json)
    {
        QFile f(file);
        QVERIFY(f.open(QIODevice::WriteOnly | QIODevice::Truncate));
        f.write(QJsonDocument(json).toJson());
    }
    void restartWith(const QJsonObject &lastSession)
    {
        const QString last = application->lastSessionPath();
        second->close();
        QTRY_VERIFY(!second);
        application->endSession();
        engine.reset();
        application.reset();
        writeJson(last, lastSession);
        relaunch();
    }
    void relaunch()
    {
        app::Application::Options options;
        options.settingsFile = dir.filePath(QStringLiteral("settings.toml"));
        options.playbackAudio = false;
        application = std::make_unique<app::Application>(options);
        loadFirstWindow();
    }
    void edit(application::DocumentId id)
    {
        auto *session = application->files().session(id);
        QVERIFY(session);
        QVERIFY(session->editDraftText(session->document().lines().front()->id, u8"edited"));
        QVERIFY(session->commitDraft());
        QTRY_VERIFY(modified(id));
    }
    static QObject *unsaved(QQuickWindow *window) { return window->findChild<QObject *>(QStringLiteral("unsavedChanges")); }
    static QVariantList reviewed(QQuickWindow *window) { return unsaved(window)->property("rows").toList(); }
    void closeDiscarding(QQuickWindow *window)
    {
        QVariantList choices;
        for (const QVariant &row : application->reviewCloseWindow(shellId(window)))
            choices << QVariantMap{{QStringLiteral("id"), row.toMap().value(QStringLiteral("id"))}, {QStringLiteral("save"), false}};
        if (choices.isEmpty())
            application->finishClose();
        else
            application->resolveClose(choices);
    }
    static QWindow *floatingOf(const QWindow *main)
    {
        for (QWindow *w : QGuiApplication::topLevelWindows())
            if (w != main && w->isVisible() && w->transientParent() == main)
                return w;
        return nullptr;
    }
    void tearDownAfterQuit()
    {
        delete second.data();
        application->settleIncubation(*engine);
        engine.reset();
        application.reset();
    }
    void hideFirst()
    {
        first()->close();
        QTRY_VERIFY(!first()->isVisible());
    }
    void quitFrom(QQuickWindow *window)
    {
        QVariant ran;
        QVERIFY(QMetaObject::invokeMethod(window, "globalHotkey", Q_RETURN_ARG(QVariant, ran),
                                          Q_ARG(QVariant, QStringLiteral("GLOBAL_QUIT"))));
        QVERIFY(ran.toBool());
    }
    QQuickWindow *newestShellWindow() const
    {
        QQuickWindow *newest = nullptr;
        for (QWindow *w : QGuiApplication::topLevelWindows())
            if (auto *shell = qobject_cast<QQuickWindow *>(w);
                shell && shell->isVisible() && shellId(shell) > (newest ? shellId(newest) : 0))
                newest = shell;
        return newest;
    }
    application::DocumentId openTab(int window, const char *name)
    {
        focus(window);
        [&] { QVERIFY(application->openFile(writeSubtitles(dir.filePath(QLatin1String(name) + u".ass"), name, 640))); }();
        for (const QVariant &row : application->windowTabs(window))
            if (row.toMap().value(QStringLiteral("title")).toString() == QLatin1String(name) + u".ass")
                return application::DocumentId{row.toMap().value(QStringLiteral("id")).toULongLong()};
        return {};
    }
    static QQuickItem *tab(QQuickWindow *window, int index)
    {
        const auto found = itemsNamed(window, QStringLiteral("documentTab%1").arg(index));
        return found.isEmpty() ? nullptr : found.front();
    }
    static QRectF sceneRect(const QQuickItem *item)
    {
        return item ? item->mapRectToScene(QRectF(0, 0, item->width(), item->height())) : QRectF();
    }
    QPoint tabCentre(QQuickWindow *window, int index) const
    {
        QRectF settled;
        for (int polish = 0; polish < 50; ++polish) {
            QQuickTest::qWaitForPolish(window);
            const QRectF now = sceneRect(tab(window, index));
            if (!now.isEmpty() && now == settled)
                return window->mapToGlobal(now.center()).toPoint();
            settled = now;
            QTest::qWait(20);
        }
        return {};
    }
    static bool onATab(QQuickWindow *window, QPoint global)
    {
        const QPointF local = window->mapFromGlobal(QPointF(global));
        for (int index = 0; QQuickItem *item = tab(window, index); ++index)
            if (sceneRect(item).contains(local))
                return true;
        return false;
    }
    void sideBySide()
    {
        first()->setGeometry(0, 0, 790, 470);
        second->setGeometry(10, 480, 790, 470);
        QTRY_COMPARE(second->position(), QPoint(10, 480));
        QTRY_VERIFY(second->property("arrangementSettled").toBool());
    }
    static void dragTab(QQuickWindow *window, QPoint from, QPoint to)
    {
        QVERIFY2(onATab(window, from), "the drag starts on a Document tab");
        const QPoint below = from + QPoint(0, 80);
        sendMouse(window, QEvent::MouseButtonPress, from, Qt::LeftButton);
        for (int i = 1; i <= 8; ++i)
            sendMouse(window, QEvent::MouseMove, from + (below - from) * i / 8, Qt::LeftButton);
        for (int i = 1; i <= 8; ++i)
            sendMouse(window, QEvent::MouseMove, below + (to - below) * i / 8, Qt::LeftButton);
        sendMouse(window, QEvent::MouseButtonRelease, to, Qt::NoButton);
    }
    QStringList menuTitles(QObject *menu) const
    {
        QStringList out;
        for (int i = 0;; ++i) {
            QObject *row = menu->findChild<QObject *>(QStringLiteral("moveTabToWindow%1").arg(i));
            if (!row)
                return out;
            out << row->property("text").toString();
        }
    }
    void loadSession(const QString &file)
    {
        const QPointer<QQuickWindow> before = second;
        const QVariantMap review = application->reviewSession(QUrl::fromLocalFile(file));
        QVERIFY(review.value(QStringLiteral("ok")).toBool());
        QVERIFY(review.value(QStringLiteral("rows")).toList().isEmpty());
        application->finishClose();
        QTRY_VERIFY(!before);
        QTRY_VERIFY((second = otherShellWindow(first())));
        QTRY_VERIFY(second->property("arrangementSettled").toBool());
    }

    std::optional<testing::WiringWarnings> wiring;

private slots:
    void init()
    {
        wiring.emplace();
        QVERIFY(QDir(dir.path()).removeRecursively() && QDir().mkpath(dir.path()));
        QVERIFY(QDir(dir.path()).mkpath(QStringLiteral("Dictionary")));
        for (const char *file : {"Dictionary/en_US.aff", "Dictionary/en_US.dic"}) {
            QFile f(dir.filePath(QLatin1String(file)));
            QVERIFY(f.open(QIODevice::WriteOnly));
            if (QByteArrayView(file).endsWith(".dic"))
                f.write("1\nHello\n");
        }
        app::Application::Options options;
        options.settingsFile = dir.filePath(QStringLiteral("settings.toml"));
        options.playbackAudio = false;
        application = std::make_unique<app::Application>(options);
        QVERIFY(application->openFile(writeSubtitles(dir.filePath(QStringLiteral("first.ass")), "first", 640,
                                                     "Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template line,"
                                                     "{\\fad(100,100)}\n")));
        firstTab = *target();
        loadFirstWindow();

        const int opened = application->openShellWindow(*engine);
        QCOMPARE(opened, 1);
        QTRY_VERIFY((second = newestShellWindow()));
        QVERIFY(QTest::qWaitForWindowExposed(second));
        application->activateShellWindow(opened);
        QTRY_VERIFY(second->property("arrangementSettled").toBool());
        QCOMPARE(application->workspace().activeWindow(), 1);
        QVERIFY(application->openFile(writeSubtitles(dir.filePath(QStringLiteral("second.ass")), "second", 1280)));
        secondTab = *target();
        QVERIFY(secondTab != firstTab);
        QCOMPARE(wiring->take(), QStringList());
    }
    void cleanup()
    {
        while (QPointer<QQuickWindow> other = application->quitApproved() ? nullptr : newestShellWindow()) {
            closeDiscarding(other);
            QTRY_VERIFY(!other);
        }
        application->setSessionRestore(0);
        application->endSession();
        application->settleIncubation(*engine);
        engine.reset();
        application.reset();
        wiring.reset();
    }

    void aLaterWindowIsBuiltInSlicesWhileTheAppKeepsRunning()
    {
        int beats = 0;
        QTimer heartbeat;
        heartbeat.setInterval(0);
        connect(&heartbeat, &QTimer::timeout, this, [&] { ++beats; });
        heartbeat.start();
        const int opened = application->openShellWindow(*engine);
        QCOMPARE(shellId(newestShellWindow()), shellId(second));
        QTRY_VERIFY(shellId(newestShellWindow()) == opened);
        QVERIFY2(beats > 1, qPrintable(QStringLiteral("%1 heartbeats while the window was built").arg(beats)));
        QTRY_VERIFY(newestShellWindow()->property("arrangementSettled").toBool());
    }

    void quittingWhileAWindowIsBuiltLeavesNothingIncubating()
    {
        QTest::failOnWarning(QRegularExpression(QStringLiteral("in the process of being created at engine destruction")));
        application->openShellWindow(*engine);
        QTRY_VERIFY(engine->incubationController()->incubatingObjectCount() > 0);
        tearDownAfterQuit();
        QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
        relaunch();
    }

    void theSecondWindowIsAFullShell()
    {
        for (const char *name : kPanels) {
            QObject *panel = dock(second, name);
            QVERIFY2(panel, name);
            QCOMPARE(panel->property("uniqueName").toString(), dock(first(), name)->property("uniqueName").toString() + u"~1");
        }
        QVERIFY(item(second, "mainTitleBar"));
        QObject *menus = second->findChild<QObject *>(QStringLiteral("appMenus"));
        QVERIFY(menus);
        QCOMPARE(menus->property("count").toInt(), first()->findChild<QObject *>(QStringLiteral("appMenus"))->property("count").toInt());
        QVERIFY(item(second, "documentTabBar")->property("shown").toBool());
        for (const char *own : {"shell", "editor", "visualTools", "videoView", "statusBar", "templateEditor", "nodeEffects", "kanjiTimer"})
            QVERIFY2(controller(second, own) != controller(first(), own), own);
        QCOMPARE(second->property("hotkeys").value<QObject *>(), first()->property("hotkeys").value<QObject *>());
        QVERIFY(second->property("workspaceLayout").value<QObject *>() != first()->property("workspaceLayout").value<QObject *>());
    }

    void eachWindowsPanelsShowItsOwnTab()
    {
        for (const int active : {0, 1, 0}) {
            application->activateShellWindow(active);
            QCOMPARE(application->workspace().activeWindow(), active);
            QCOMPARE(editorText(first()), QStringLiteral("first"));
            QCOMPARE(editorText(second), QStringLiteral("second"));
            QCOMPARE(controller(first(), "shell")->property("editingTitle").toString(), QStringLiteral("first.ass"));
            QCOMPARE(controller(second, "shell")->property("editingTitle").toString(), QStringLiteral("second.ass"));
            QVERIFY2(statusFields(first()).contains(QStringLiteral("640 \u00D7 360")), qPrintable(statusFields(first()).join(u'|')));
            QVERIFY2(statusFields(second).contains(QStringLiteral("1280 \u00D7 720")), qPrintable(statusFields(second).join(u'|')));
        }
    }

    void eachWindowsStatusBarAndEditorFollowOnlyItsTabsTimecodes()
    {
        const QString timecodes = dir.filePath(QStringLiteral("second-timecodes.txt"));
        {
            QFile file(timecodes);
            QVERIFY(file.open(QIODevice::WriteOnly));
            file.write("# timecode format v2\n0\n100\n200\n300\n");
        }
        const auto fpsTip = [](QQuickWindow *window) {
            return controller(window, "statusBar")->property("tooltips").toStringList()[ui::StatusBarController::FramesPerSecond];
        };
        const auto timed = [](QQuickWindow *window) { return controller(window, "editor")->property("framesShown").toBool(); };
        for (QQuickWindow *window : {first(), second.data()})
            QVERIFY(controller(window, "editor")->setProperty("showFrames", true));
        QCOMPARE(application->openTimecodesFile(timecodes), QString());
        for (const int active : {1, 0, 1}) {
            application->activateShellWindow(active);
            QCOMPARE(application->workspace().activeWindow(), active);
            QVERIFY2(fpsTip(second).contains(QStringLiteral("second-timecodes.txt")), qPrintable(fpsTip(second)));
            QVERIFY2(!fpsTip(first()).contains(QStringLiteral("second-timecodes.txt")), qPrintable(fpsTip(first())));
            QTRY_VERIFY(timed(second));
            QVERIFY(!timed(first()));
        }
    }

    void eachWindowsOverlayDrawsOnItsOwnPicture()
    {
        for (const auto &[window, size] : {std::pair{0, "640:360"}, std::pair{1, "1280:720"}}) {
            focus(window);
            application->video().openVideo(QStringLiteral("?dummy:25.000000:250:%1:47:163:254:").arg(QLatin1String(size)));
            QTRY_VERIFY_WITH_TIMEOUT(application->video().hasVideo(), 20000);
            QVERIFY(application->video().showFrameAt(37));
            QTRY_COMPARE_WITH_TIMEOUT(shownFrame(shellWindow(window)), 37, 20000);
        }
        for (QQuickWindow *window : {first(), second.data()})
            QVERIFY(QMetaObject::invokeMethod(controller(window, "visualTools"), "selectFamily", Q_ARG(int, 1)));
        for (const int active : {1, 0, 1}) {
            focus(active);
            for (QQuickWindow *window : {first(), second.data()})
                QTRY_VERIFY_WITH_TIMEOUT(!overlay(window).isEmpty(), 20000);
        }
    }

    void aResolutionQuestionWaitsForItsOwnWindowAndAsksOnce()
    {
        QSignalSpy asked(application.get(), &app::Application::resolutionMismatch);
        QCOMPARE(application->workspace().activeWindow(), 1);
        videoOf(first())->openVideo(QStringLiteral("?dummy:25.000000:250:1280:720:47:163:254:"));
        QTRY_VERIFY_WITH_TIMEOUT(ready(first()), 20000);
        QVERIFY(videoOf(first())->showFrameAt(37));
        QTRY_COMPARE_WITH_TIMEOUT(shownFrame(first()), 37, 20000);
        QCOMPARE(asked.count(), 0);
        application->activateShellWindow(0);
        QVERIFY(videoOf(first())->showFrameAt(38));
        QTRY_COMPARE_WITH_TIMEOUT(asked.count(), 1, 20000);
        QCOMPARE(asked.first().first().toMap().value(QStringLiteral("subsWidth")).toInt(), 640);
        application->activateShellWindow(1);
        application->activateShellWindow(0);
        QVERIFY(videoOf(first())->showFrameAt(39));
        QTRY_COMPARE(shownFrame(first()), 39);
        QCOMPARE(asked.count(), 1);
    }

    void anEditReachesAnotherWindowOnlyWhenItChangesThatWindowsTab()
    {
        QCOMPARE(application->workspace().activeWindow(), 1);
        QSignalSpy firstGrid(controller(first(), "shell"), SIGNAL(targetsChanged()));
        QSignalSpy firstStatus(controller(first(), "statusBar"), SIGNAL(changed()));
        auto *editor = controller(second, "editor");
        QVERIFY(QMetaObject::invokeMethod(editor, "setActorText", Q_ARG(QString, QStringLiteral("Actor"))));
        bool committed = false;
        QVERIFY(QMetaObject::invokeMethod(editor, "commit", Q_RETURN_ARG(bool, committed)));
        QVERIFY(committed);
        QTRY_VERIFY(modified(secondTab));
        QCOMPARE(firstGrid.count(), 0);
        QCOMPARE(firstStatus.count(), 0);
        QCOMPARE(editorText(first()), QStringLiteral("first"));

        auto *firstSession = application->files().session(firstTab);
        QVERIFY(firstSession);
        const auto line = firstSession->document().lines().front()->id;
        QVERIFY(firstSession->editDraftText(line, u8"first, changed elsewhere"));
        QVERIFY(firstSession->commitDraft());
        QVERIFY(QMetaObject::invokeMethod(editor, "setActorText", Q_ARG(QString, QStringLiteral("Other"))));
        QVERIFY(QMetaObject::invokeMethod(editor, "commit", Q_RETURN_ARG(bool, committed)));
        QCOMPARE(application->workspace().activeWindow(), 1);
        QTRY_COMPARE(editorText(first()), QStringLiteral("first, changed elsewhere"));
        QVERIFY(firstGrid.count() > 0);
    }

    void eachWindowsToolPanelsShowItsOwnTab()
    {
        openToolPanels();
        for (const int active : {1, 0, 1}) {
            focus(active);
            QTRY_COMPARE(styleRows(first()), (QStringList{QStringLiteral("Default:2"), QStringLiteral("firstStyle:0")}));
            QTRY_COMPARE(styleRows(second), (QStringList{QStringLiteral("Default:1"), QStringLiteral("secondStyle:0")}));
            QCOMPARE(templates(first()), 1);
            QCOMPARE(templates(second), 0);
            QCOMPARE(kanjiStyles(first()), (QStringList{QStringLiteral("Default"), QStringLiteral("firstStyle")}));
            QCOMPARE(kanjiStyles(second), (QStringList{QStringLiteral("Default"), QStringLiteral("secondStyle")}));
            raiseFind(active);
            QTRY_COMPARE(findCount(first()), QStringLiteral("1 match(es)"));
            QTRY_COMPARE(findCount(second), QStringLiteral("No matches"));
            raise("timingDock", active);
            QTRY_COMPARE(shiftedText(first()), QStringLiteral("first"));
            QTRY_COMPARE(shiftedText(second), QStringLiteral("second"));
            raise("spellDock", active);
            QTRY_COMPARE(misspelling(first()), QStringLiteral("first"));
            QTRY_COMPARE(misspelling(second), QStringLiteral("second"));
        }
    }

    void anEditReachesAnotherWindowsToolPanelsOnlyForItsDocument()
    {
        openToolPanels();
        focus(1);
        const auto edit = [](application::EditSession *session, const char8_t *text, const char8_t *style) {
            QVERIFY(session);
            const auto line = session->document().lines().front()->id;
            application::DraftChange change;
            change.text = text;
            change.style = style;
            QVERIFY(session->editDraft(line, change));
            QVERIFY(session->commitDraft());
        };
        const auto commitActor = [this](const QString &actor) {
            auto *editor = controller(second, "editor");
            QVERIFY(QMetaObject::invokeMethod(editor, "setActorText", Q_ARG(QString, actor)));
            bool committed = false;
            QVERIFY(QMetaObject::invokeMethod(editor, "commit", Q_RETURN_ARG(bool, committed)));
            QVERIFY(committed);
        };
        edit(application->files().session(secondTab), u8"in it is", u8"secondStyle");
        application->editor().reloadFromSession();
        commitActor(QStringLiteral("Actor"));
        raiseFind(1);
        QTRY_COMPARE(findCount(second), QStringLiteral("3 match(es)"));
        QTRY_COMPARE(styleRows(second), (QStringList{QStringLiteral("Default:0"), QStringLiteral("secondStyle:1")}));
        raise("timingDock", 1);
        QTRY_COMPARE(shiftedText(second), QStringLiteral("in it is"));
        QTest::qWait(300);
        QCOMPARE(shiftedText(first()), QStringLiteral("first"));
        raiseFind(1);
        QTest::qWait(300);
        QCOMPARE(findCount(first()), QStringLiteral("1 match(es)"));
        QCOMPARE(styleRows(first()), (QStringList{QStringLiteral("Default:2"), QStringLiteral("firstStyle:0")}));
        QCOMPARE(templates(first()), 1);

        raise("timingDock", 1);
        edit(application->files().session(firstTab), u8"it is", u8"firstStyle");
        commitActor(QStringLiteral("Other"));
        QCOMPARE(application->workspace().activeWindow(), 1);
        QTRY_COMPARE(shiftedText(first()), QStringLiteral("it is"));
        QTRY_COMPARE(styleRows(first()), (QStringList{QStringLiteral("Default:1"), QStringLiteral("firstStyle:1")}));
        QCOMPARE(shiftedText(second), QStringLiteral("in it is"));
        raiseFind(1);
        QTRY_COMPARE(findCount(first()), QStringLiteral("2 match(es)"));
        QCOMPARE(findCount(second), QStringLiteral("3 match(es)"));
    }

    void eachWindowShowsItsOwnTabs()
    {
        QCOMPARE(rows(0).size(), 1);
        QCOMPARE(rows(1).size(), 1);
        QCOMPARE(rows(0).first().toMap().value(QStringLiteral("id")).toULongLong(), firstTab.value);
        QCOMPARE(rows(1).first().toMap().value(QStringLiteral("id")).toULongLong(), secondTab.value);
        QCOMPARE(application->windowCurrentTab(0), 0);
        QVERIFY(!application->windowHome(0));

        application->activateShellWindow(0);
        QCOMPARE(target(), firstTab);
        application->activateShellWindow(1);
        QCOMPARE(target(), secondTab);
    }

    void aToolInTheInactiveWindowsPanelActsOnThatWindowsTab()
    {
        application->activateShellWindow(0);
        QCOMPARE(target(), firstTab);
        QQuickItem *lineText = item(second, "lineText");
        click(second, lineText);
        QCOMPARE(target(), secondTab);
        QTRY_VERIFY(lineText->hasActiveFocus() || second->activeFocusItem());
        QTest::keyClick(second, Qt::Key_End);
        for (const char c : std::string_view(" edited"))
            QTest::keyClick(second, c);
        QTest::keyClick(second, Qt::Key_Return, Qt::ControlModifier);
        QTRY_VERIFY(modified(secondTab));
        QVERIFY(!modified(firstTab));
    }

    void aMenuCommandActsOnItsWindowsTab()
    {
        application->activateShellWindow(0);
        QCOMPARE(target(), firstTab);
        click(second, item(second, "fileMenuBarItem"));
        QCOMPARE(target(), secondTab);
        QQuickItem *close = nullptr;
        QTRY_VERIFY((close = item(second, "closeMenuItem")) && close->isVisible());
        click(second, close);
        QTRY_VERIFY(rows(1).isEmpty());
        QCOMPARE(rows(0).size(), 1);
    }

    void aThemeChangeAppliesToBothWindows()
    {
        const QColor before = first()->color();
        QCOMPARE(second->color(), before);
        const bool light = before.lightness() > 127;
        application->applySettings({{QStringLiteral("appearance.followSystem"), false},
                                    {QStringLiteral("appearance.theme"), light ? QStringLiteral("dark") : QStringLiteral("light")}});
        QTRY_VERIFY(first()->color() != before);
        QCOMPARE(second->color(), first()->color());
    }

    void focusingAWindowRetargetsItsHotkeys()
    {
        first()->requestActivate();
        QTRY_COMPARE(QGuiApplication::focusWindow(), first());
        QTRY_COMPARE(target(), firstTab);
        second->requestActivate();
        QTRY_COMPARE(QGuiApplication::focusWindow(), second.get());
        QTRY_COMPARE(target(), secondTab);
        QTest::keyClick(second, Qt::Key_W, Qt::ControlModifier);
        QTRY_VERIFY(rows(1).isEmpty());
        QCOMPARE(rows(0).size(), 1);
        QVERIFY(application->windowHome(1));
        QVERIFY(!application->windowHome(0));
    }

    void eachWindowFloatsAndDocksItsOwnPanels()
    {
        QObject *video = dock(second, "videoDock");
        QVERIFY(video->setProperty("isFloating", true));
        QTRY_VERIFY(video->property("isFloating").toBool());
        QVERIFY(!dock(first(), "videoDock")->property("isFloating").toBool());
        QVERIFY(video->setProperty("isFloating", false));
        QTRY_VERIFY(!video->property("isFloating").toBool());
        QVERIFY(dock(second, "videoDock")->property("isOpen").toBool());
    }

    void aPanelDoesNotDockIntoTheOtherWindow()
    {
        if (QGuiApplication::platformName() != QLatin1String("offscreen"))
            QSKIP("a synthetic drag between windows needs the offscreen platform");
        second->setPosition(first()->x() + first()->width() + 40, first()->y());
        QObject *audio = dock(second, "audioDock");
        QVERIFY(audio->setProperty("isFloating", true));
        QQuickItem *bar = nullptr;
        QTRY_VERIFY((bar = header(QStringLiteral("Audio~1"))) && bar->window() != second);
        QWindow *floating = bar->window();
        QTRY_VERIFY(floating->isExposed());
        QQuickItem *title = childNamed(bar, QStringLiteral("dockTitleText"));
        QVERIFY(title);

        QVERIFY(!dragOverGrid(floating, title, first()));
        QTest::qWait(200);
        QVERIFY(audio->property("isFloating").toBool());
        QCOMPARE(header(QStringLiteral("Audio~1"))->window(), floating);

        QVERIFY(dragOverGrid(floating, title, second));
        QTRY_VERIFY(!audio->property("isFloating").toBool());
        QCOMPARE(header(QStringLiteral("Audio~1"))->window(), second.get());
    }

    void savedLayoutsUseTheFirstWindowsNames()
    {
        auto *layouts = qobject_cast<ui::WorkspaceLayoutController *>(second->property("workspaceLayout").value<QObject *>());
        QVERIFY(layouts);
        QVERIFY(layouts->saveLayoutAs(QStringLiteral("From the second")));
        QFile saved(layouts->savedLayoutsFile());
        QVERIFY(saved.open(QIODevice::ReadOnly));
        const QByteArray text = saved.readAll();
        saved.close();
        QVERIFY(text.contains("From the second"));
        QVERIFY(!text.contains("~1"));
        QVERIFY(!text.contains("\"w1\""));
        QVERIFY(!application->workspaceLayout().savedLayoutNamed(QStringLiteral("From the second")).isEmpty());
        QVERIFY(application->workspaceLayout().applySavedLayout(QStringLiteral("From the second")));
    }

    void aHotkeyChangeAppliesToBothWindows()
    {
        QVERIFY(QMetaObject::invokeMethod(second.get(), "buildMenus"));
        QVERIFY(QMetaObject::invokeMethod(second.get(), "buildPanelBodies"));
        QObject *firstClose = first()->findChild<QObject *>(QStringLiteral("closeMenuItem"));
        QObject *secondClose = second->findChild<QObject *>(QStringLiteral("closeMenuItem"));
        QVERIFY(firstClose && secondClose);
        const QString before = firstClose->property("keysText").toString();
        QCOMPARE(secondClose->property("keysText").toString(), before);
        auto &hotkeys = application->hotkeys();
        const QVariantMap close = hotkeys.gestureTarget(QStringLiteral("GLOBAL_CLOSE_PAGE"));
        const QString defaultKeys = hotkeys.accelOf(QStringLiteral("GLOBAL_CLOSE_PAGE"), 0);
        QVERIFY(!defaultKeys.isEmpty());
        const auto bind = [&](const QString &accel) {
            hotkeys.gestureMap(close.value(QStringLiteral("id")).toInt(), close.value(QStringLiteral("name")).toString(),
                               accel, 0, QStringLiteral("cancel"));
        };
        bind(QStringLiteral("Ctrl-Alt-K"));
        QTRY_VERIFY(firstClose->property("keysText").toString() != before);
        QCOMPARE(secondClose->property("keysText").toString(), firstClose->property("keysText").toString());

        bind(defaultKeys);
        QCOMPARE(hotkeys.accelOf(QStringLiteral("GLOBAL_CLOSE_PAGE"), 0), defaultKeys);
        QTRY_COMPARE(firstClose->property("keysText").toString(), before);
        QCOMPARE(secondClose->property("keysText").toString(), before);
    }

    void aTaskToastOpensInTheWindowOfItsTabWhileAnotherIsActive()
    {
        focus(0);
        application->addPage();
        const application::DocumentId untitled = *target();
        QCOMPARE(application->windowOfTab(untitled.value), 0);
        focus(1);
        QCOMPARE(target(), secondTab);
        const QStringList before = toastTitles(first());
        QSignalSpy noticed(&application->log(), &ui::LogController::noticed);
        QVERIFY(!application->saveDocument(untitled.value));
        QCOMPARE(noticed.size(), 1);
        QCOMPARE(noticed.first().at(5).toInt(), 0);
        QTRY_COMPARE(toastTitles(first()).size(), before.size() + 1);
        QCOMPARE(application->workspace().activeWindow(), 1);
        QVERIFY(toastTitles(second).isEmpty());
    }

    void aTaskQuestionOpensInTheWindowOfItsTabWhileAnotherIsActive()
    {
        application->activateShellWindow(0);
        QVERIFY(QMetaObject::invokeMethod(first(), "showPanel", Q_ARG(QVariant, QVariant::fromValue(dock(first(), "searchDock")))));
        QObject *question = nullptr;
        QTRY_VERIFY((question = first()->findChild<QObject *>(QStringLiteral("findQuestion"))));
        application->activateShellWindow(1);
        emit application->findQuestion(0, QStringLiteral("styles"), {{QStringLiteral("title"), QStringLiteral("Find")},
                                              {QStringLiteral("text"), QStringLiteral("a.ass has no style named “X”.")},
                                              {QStringLiteral("severity"), QStringLiteral("warning")}},
                                       0);
        QTRY_VERIFY(question->property("opened").toBool());
        QObject *other = second->findChild<QObject *>(QStringLiteral("findQuestion"));
        QVERIFY(!other || !other->property("opened").toBool());
        QCOMPARE(application->workspace().activeWindow(), 1);
    }

    void aQuestionAboutTheEditingTabOpensOnlyInItsWindow()
    {
        application->activateShellWindow(1);
        emit application->groupBreakRefused(1, QStringLiteral("Intro"));
        QObject *box = second->findChild<QObject *>(QStringLiteral("groupBreakBox"));
        QTRY_VERIFY(box->property("visible").toBool());
        QVERIFY(!first()->findChild<QObject *>(QStringLiteral("groupBreakBox"))->property("visible").toBool());
        QMetaObject::invokeMethod(box, "close");
    }

    void aNoticeOfNoTabOpensOnceInTheActiveWindow()
    {
        for (const int active : {1, 0}) {
            application->activateShellWindow(active);
            QQuickWindow *shown = shellWindow(active);
            QQuickWindow *other = shellWindow(1 - active);
            const int logged = application->log().entries()->rowCount();
            const QStringList otherBefore = toastTitles(other);
            const QStringList shownBefore = toastTitles(shown);
            emit application->updates().finished(QStringLiteral("current"), {}, true);
            emit application->crashReports().freezeNoticed(30);
            QTRY_COMPARE(toastTitles(shown).size(), shownBefore.size() + 2);
            QCOMPARE(toastTitles(other), otherBefore);
            QCOMPARE(application->log().entries()->rowCount(), logged + 2);
        }
    }

    void eachWindowShowsItsOwnVideoAndKeepsItWhileAnotherIsActive()
    {
        openVideoIn(0, "long.mkv", 30);
        openVideoIn(1, "longaudio.mkv", 12);
        QVERIFY(videoOf(first()) != videoOf(second));
        QVERIFY(audioOf(first()) != audioOf(second));
        for (const int active : {0, 1, 0, 1}) {
            focus(active);
            QCOMPARE(&application->video(), videoOf(shellWindow(active)));
            QCOMPARE(&application->audio(), audioOf(shellWindow(active)));
            QVERIFY(ready(first()) && ready(second));
            QCOMPARE(videoName(first()), QStringLiteral("long.mkv"));
            QCOMPARE(shownFrame(first()), 30);
            QCOMPARE(videoName(second), QStringLiteral("longaudio.mkv"));
            QCOMPARE(shownFrame(second), 12);
        }
    }

    void switchingTabsSwapsOnlyThatWindowsVideo()
    {
        openVideoIn(0, "long.mkv", 30);
        openVideoIn(1, "longaudio.mkv", 12);
        focus(1);
        application->addPage();
        QVERIFY(!videoOf(second)->hasVideo());
        QVERIFY(ready(first()));
        QCOMPARE(shownFrame(first()), 30);
        application->selectTab(0);
        QCOMPARE(*target(), secondTab);
        QTRY_VERIFY_WITH_TIMEOUT(ready(second), 30000);
        QCOMPARE(videoName(second), QStringLiteral("longaudio.mkv"));
        QTRY_COMPARE_WITH_TIMEOUT(shownFrame(second), 12, 20000);
        QCOMPARE(shownFrame(first()), 30);
    }

    void playingInOneWindowPausesTheOtherWhichKeepsItsFrame()
    {
        openVideoIn(0, "long.mkv", 30);
        openVideoIn(1, "longaudio.mkv", 12);
        focus(0);
        QVERIFY(videoOf(first())->play());
        QVERIFY(videoOf(first())->playing());
        focus(1);
        QVERIFY(videoOf(first())->playing());
        QVERIFY(videoOf(second)->play());
        QVERIFY(videoOf(second)->playing());
        QVERIFY(!videoOf(first())->playing());
        QVERIFY(ready(first()));
        QVERIFY(videoOf(first())->session().lastFrame());
        QVERIFY(shownFrame(first()) >= 30);
        QVERIFY(videoOf(second)->pause());
    }

    void playingAudioInOneWindowPausesTheOthersVideoAndTheOtherWay()
    {
        openVideoIn(0, "long.mkv", 30);
        openVideoIn(1, "longaudio.mkv", 12);
        QTRY_VERIFY_WITH_TIMEOUT(audioOf(second)->ready(), 30000);
        focus(0);
        QVERIFY(videoOf(first())->play());
        focus(1);
        audioOf(second)->playRange(0, 5000);
        QVERIFY(!videoOf(first())->playing());
        QTRY_VERIFY(audioOf(second)->playing());
        focus(0);
        QVERIFY(videoOf(first())->play());
        QVERIFY(!audioOf(second)->playing());
        QVERIFY(videoOf(first())->pause());
    }

    void aTabMovedToAnotherWindowKeepsItsVideoPosition()
    {
        openVideoIn(1, "longaudio.mkv", 12);
        QVERIFY(application->moveTab(secondTab.value, 0, -1));
        QTRY_VERIFY(!second);
        QCOMPARE(application->workspace().window(secondTab), 0);
        QTRY_VERIFY_WITH_TIMEOUT(ready(first()), 30000);
        QCOMPARE(videoName(first()), QStringLiteral("longaudio.mkv"));
        QTRY_COMPARE_WITH_TIMEOUT(shownFrame(first()), 12, 20000);
    }

    void closingAPlayingWindowLeavesTheOtherWindowsVideo()
    {
        openVideoIn(0, "long.mkv", 30);
        openVideoIn(1, "longaudio.mkv", 12);
        QVERIFY(videoOf(second)->play());
        closeDiscarding(second);
        QTRY_VERIFY(!second);
        QCOMPARE(application->workspace().activeWindow(), 0);
        QCOMPARE(&application->video(), videoOf(first()));
        QVERIFY(ready(first()));
        QCOMPARE(shownFrame(first()), 30);
        QVERIFY(videoOf(first())->play());
        QVERIFY(videoOf(first())->pause());
    }

    void audioOpeningInAnInactiveWindowShowsItsPanelWithoutTakingTheFocus()
    {
        focus(1);
        audioOf(first())->openAudio(QStringLiteral(HIKARI_MEDIA_FIXTURES "/longaudio.mkv"));
        QTRY_VERIFY_WITH_TIMEOUT(audioOf(first())->ready(), 30000);
        QCoreApplication::processEvents();
        QVERIFY(dock(first(), "audioDock")->property("isOpen").toBool());
        QCOMPARE(QGuiApplication::focusWindow(), second.data());
        QCOMPARE(application->workspace().activeWindow(), shellId(second));
    }

    void audioOpeningBehindItsWindowsQuestionLeavesTheQuestionFocused()
    {
        openVideoIn(0, "long.mkv", 30);
        QTRY_VERIFY(QGuiApplication::focusWindow() && QGuiApplication::focusWindow()->transientParent() == first());
        QWindow *question = QGuiApplication::focusWindow();
        audioOf(first())->openAudio(QStringLiteral(HIKARI_MEDIA_FIXTURES "/longaudio.mkv"));
        QTRY_VERIFY_WITH_TIMEOUT(audioOf(first())->ready(), 30000);
        QCoreApplication::processEvents();
        QCOMPARE(QGuiApplication::focusWindow(), question);
    }

    void aSessionReopensEachWindowWithItsTabsAndPlace()
    {
        const QRect firstPlace(30, 60, 900, 650);
        const QRect secondPlace(100, 120, 900, 650);
        first()->setGeometry(firstPlace);
        second->setGeometry(secondPlace);
        QTRY_COMPARE(first()->geometry(), firstPlace);
        QTRY_COMPARE(second->geometry(), secondPlace);
        application->activateShellWindow(0);
        QVERIFY(application->openFile(writeSubtitles(dir.filePath(QStringLiteral("third.ass")), "third", 640)));
        application->selectTab(0);
        QCOMPARE(titles(0), (QStringList{"first.ass*", "third.ass"}));
        application->activateShellWindow(1);
        const QString file = dir.filePath(QStringLiteral("two.hksession"));
        const QJsonObject saved = saveSession(file);
        QCOMPARE(saved.value(QStringLiteral("windows")).toArray().size(), 2);

        first()->setGeometry(QRect(10, 10, 700, 500));
        application->activateShellWindow(0);
        loadSession(file);
        QTRY_COMPARE(first()->geometry(), firstPlace);
        QTRY_COMPARE(second->geometry(), secondPlace);
        QCOMPARE(titles(0), (QStringList{"first.ass*", "third.ass"}));
        QCOMPARE(titles(shellId(second)), (QStringList{"second.ass*"}));
        QCOMPARE(application->workspace().activeWindow(), shellId(second));
        QCOMPARE(application->workspace().title(*target()) ? *application->workspace().title(*target()) : std::string(),
                 std::string("second.ass"));
    }

    void quittingBringsEveryWindowBack()
    {
        const QRect secondPlace(100, 120, 900, 650);
        second->setGeometry(secondPlace);
        QTRY_COMPARE(second->geometry(), secondPlace);
        application->setSessionRestore(2);
        QVERIFY(application->reviewClose(QStringLiteral("quit")).isEmpty());
        application->finishClose();
        QVERIFY(application->quitApproved());
        QTRY_VERIFY(!first()->isVisible());
        QTRY_VERIFY(!second || !second->isVisible());
        tearDownAfterQuit();

        relaunch();
        QTRY_VERIFY((second = otherShellWindow(first())));
        QTRY_COMPARE(titles(shellId(second)), (QStringList{"second.ass*"}));
        QTRY_COMPARE(second->geometry(), secondPlace);
        QCOMPARE(titles(0), (QStringList{"first.ass*"}));
    }

    void quittingFromTheSecondWindowBringsEachWindowBackToItsOwnPlace()
    {
        const QRect firstPlace(40, 60, 900, 650);
        const QRect secondPlace(300, 200, 900, 650);
        first()->setGeometry(firstPlace);
        second->setGeometry(secondPlace);
        QTRY_COMPARE(first()->geometry(), firstPlace);
        QTRY_COMPARE(second->geometry(), secondPlace);
        QCOMPARE(application->workspace().activeWindow(), 1);
        application->setSessionRestore(2);
        QVERIFY(application->reviewClose(QStringLiteral("quit")).isEmpty());
        application->finishClose();
        QVERIFY(application->quitApproved());
        QTRY_VERIFY(!first()->isVisible());
        QTRY_VERIFY(!second || !second->isVisible());
        tearDownAfterQuit();

        relaunch();
        QTRY_VERIFY((second = otherShellWindow(first())));
        QTRY_VERIFY(second->property("arrangementSettled").toBool());
        QTRY_COMPARE(second->geometry(), secondPlace);
        QTRY_COMPARE(first()->geometry(), firstPlace);
    }

    void aCrashRestoreReopensEveryWindow()
    {
        const QRect secondPlace(100, 120, 900, 650);
        second->setGeometry(secondPlace);
        QTRY_COMPARE(second->geometry(), secondPlace);
        QJsonObject crashed = saveSession(dir.filePath(QStringLiteral("crashed.hksession")));
        QVERIFY(!crashed.isEmpty());
        crashed.insert(QStringLiteral("closed"), false);
        restartWith(crashed);

        QCOMPARE(application->startupOffer(), QStringLiteral("crash"));
        const QVariantMap review = application->reviewStartupSession();
        QVERIFY(review.value(QStringLiteral("ok")).toBool());
        application->finishClose();
        QTRY_VERIFY((second = otherShellWindow(first())));
        QTRY_COMPARE(second->geometry(), secondPlace);
        QCOMPARE(titles(0), (QStringList{"first.ass*"}));
        QCOMPARE(titles(shellId(second)), (QStringList{"second.ass*"}));
        QCOMPARE(application->workspace().activeWindow(), shellId(second));
    }

    void startingWithTheLastSessionOpensEachWindowOnce()
    {
        application->setSessionRestore(2);
        QJsonObject closed = saveSession(dir.filePath(QStringLiteral("closed.hksession")));
        QVERIFY(!closed.isEmpty());
        closed.insert(QStringLiteral("closed"), true);
        restartWith(closed);

        QTRY_VERIFY((second = otherShellWindow(first())));
        QTRY_COMPARE(titles(shellId(second)), (QStringList{"second.ass*"}));
        const int reopened = shellId(second);
        QTest::qWait(500);
        QCOMPARE(otherShellWindow(first()), second.data());
        QCOMPARE(shellId(second), reopened);
        QVERIFY(!otherShellWindow(second));
        QCOMPARE(titles(0), (QStringList{"first.ass*"}));
    }

    void aWindowOffEveryScreenComesBackWholeOnThePrimary()
    {
        const QString file = dir.filePath(QStringLiteral("gone.hksession"));
        QJsonObject session = saveSession(file);
        QJsonArray windows = session.value(QStringLiteral("windows")).toArray();
        QCOMPARE(windows.size(), 2);
        const QRect primary = QGuiApplication::primaryScreen()->availableGeometry();
        QJsonObject gone = windows[1].toObject();
        gone.insert(QStringLiteral("x"), primary.right() + 2000);
        gone.insert(QStringLiteral("y"), primary.top() + 100);
        windows[1] = gone;
        QJsonObject maximized = windows[0].toObject();
        maximized.insert(QStringLiteral("maximized"), true);
        windows[0] = maximized;
        session.insert(QStringLiteral("windows"), windows);
        writeJson(file, session);

        loadSession(file);
        QTRY_VERIFY(primary.contains(second->frameGeometry()));
        QVERIFY(!(second->windowStates() & Qt::WindowMaximized));
        QTRY_VERIFY(first()->windowStates() & Qt::WindowMaximized);
    }

    void quittingKeepsTheActiveWindowsArrangementForTheNextStart()
    {
        auto *secondLayout = qobject_cast<ui::WorkspaceLayoutController *>(second->property("workspaceLayout").value<QObject *>());
        QVERIFY(secondLayout);
        QVERIFY(secondLayout->applyPreset(QStringLiteral("Timing")));
        QCOMPARE(application->workspaceLayout().preset(), QStringLiteral("Editing"));
        QCOMPARE(application->workspace().activeWindow(), 1);
        QVERIFY(application->saveLayoutForQuit());
        QByteArray text;
        {
            QFile layout(dir.filePath(QStringLiteral("layout.json")));
            QVERIFY(layout.open(QIODevice::ReadOnly));
            text = layout.readAll();
        }
        QVERIFY(QFile::remove(dir.filePath(QStringLiteral("layout.json"))));
        QString problem, preset;
        QVERIFY(ui::WorkspaceLayoutController::payloadOf(text, &problem, &preset));
        QCOMPARE(preset, QStringLiteral("Timing"));
        QCOMPARE(application->workspaceLayout().preset(), QStringLiteral("Editing"));
    }

    void closingAWindowReviewsOnlyItsTabs()
    {
        edit(firstTab);
        edit(secondTab);
        second->close();
        QTRY_COMPARE(reviewed(second).size(), 1);
        QCOMPARE(reviewed(second).first().toMap().value(QStringLiteral("id")).toULongLong(), secondTab.value);
        QCOMPARE(application->closeKind(), QStringLiteral("window"));
        QVERIFY(reviewed(first()).isEmpty());
        QVERIFY(QMetaObject::invokeMethod(unsaved(second), "cancel"));
        QVERIFY(QMetaObject::invokeMethod(unsaved(second), "close"));
        QVERIFY(second && second->isVisible());
        QVERIFY(dock(second, "gridDock")->property("isOpen").toBool());
        QVERIFY(modified(secondTab));

        second->close();
        QTRY_COMPARE(reviewed(second).size(), 1);
        QVERIFY(QMetaObject::invokeMethod(unsaved(second), "discardAll"));
        QTRY_VERIFY(!second);
        QVERIFY(first()->isVisible());
        QVERIFY(!application->quitApproved());
        QCOMPARE(application->workspace().allTabs(), (std::vector{firstTab}));
        QCOMPARE(application->workspace().activeWindow(), 0);
        QVERIFY(modified(firstTab));
    }

    void aClosedWindowLeavesNoneOfItsPanels()
    {
        const QString suffix = QStringLiteral("~%1").arg(shellId(second));
        const auto panelsOfSecond = [&] {
            QStringList out;
            for (const auto *dock : KDDockWidgets::DockRegistry::self()->dockwidgets())
                if (dock->uniqueName().endsWith(suffix))
                    out << dock->uniqueName();
            return out;
        };
        QVERIFY(panelsOfSecond().contains(QStringLiteral("Editor") + suffix));
        QPointer<QQuickWindow> closing = second;
        closeDiscarding(closing);
        QTRY_VERIFY(!closing);
        QTRY_COMPARE(panelsOfSecond(), QStringList());
    }

    void aClosedWindowLeavesTheCrashSession()
    {
        second->close();
        QTRY_VERIFY(!second);
        QFile file(application->lastSessionPath());
        QVERIFY(file.open(QIODevice::ReadOnly));
        const QJsonObject saved = QJsonDocument::fromJson(file.readAll()).object();
        QCOMPARE(saved.value(QStringLiteral("closed")).toBool(true), false);
        QVERIFY(saved.value(QStringLiteral("windows")).toArray().size() <= 1);
        const QJsonArray tabs = saved.value(QStringLiteral("tabs")).toArray();
        QCOMPARE(tabs.size(), 1);
        QVERIFY(tabs.first().toObject().value(QStringLiteral("subtitles")).toString().endsWith(QStringLiteral("first.ass")));
    }

    void aWindowClosedRightAfterQueuingWorkLeavesNothingBehind()
    {
        QTest::failOnWarning(QRegularExpression(QStringLiteral("of null")));
        QPointer<QQuickWindow> closing = second;
        QVERIFY(QMetaObject::invokeMethod(closing, "toggleSideBar", Q_ARG(QVariant, true)));
        QVERIFY(QMetaObject::invokeMethod(closing, "setPanelFloating",
                                          Q_ARG(QVariant, QVariant::fromValue(dock(closing, "gridDock"))),
                                          Q_ARG(QVariant, false)));
        emit application->tabShown(0);
        closing->close();
        QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
        QVERIFY(!closing);
        QTest::qWait(100);
        QVERIFY(first()->isVisible());
        QVERIFY(dock(first(), "gridDock")->property("isOpen").toBool());
    }

    void closingTheLastWindowQuits()
    {
        second->close();
        QTRY_VERIFY(!second);
        edit(firstTab);
        first()->close();
        QTRY_COMPARE(reviewed(first()).size(), 1);
        QCOMPARE(application->closeKind(), QStringLiteral("quit"));
        QVERIFY(QMetaObject::invokeMethod(unsaved(first()), "discardAll"));
        QTRY_VERIFY(application->quitApproved());
        QTRY_VERIFY(!first()->isVisible());
    }

    void altF4ClosesOnlyTheWindowItIsPressedIn()
    {
        edit(firstTab);
        edit(secondTab);
        second->requestActivate();
        QTRY_COMPARE(QGuiApplication::focusWindow(), second.get());
        QTest::keyClick(second, Qt::Key_F4, Qt::AltModifier);
        QTRY_COMPARE(reviewed(second).size(), 1);
        QCOMPARE(reviewed(second).first().toMap().value(QStringLiteral("id")).toULongLong(), secondTab.value);
        QCOMPARE(application->closeKind(), QStringLiteral("window"));
        QVERIFY(reviewed(first()).isEmpty());
        QVERIFY(QMetaObject::invokeMethod(unsaved(second), "discardAll"));
        QTRY_VERIFY(!second);
        QVERIFY(first()->isVisible());
        QVERIFY(!application->quitApproved());
        QVERIFY(modified(firstTab));
        QFile file(application->lastSessionPath());
        QVERIFY(file.open(QIODevice::ReadOnly));
        const QJsonObject saved = QJsonDocument::fromJson(file.readAll()).object();
        QCOMPARE(saved.value(QStringLiteral("closed")).toBool(true), false);
        QVERIFY(saved.value(QStringLiteral("windows")).toArray().size() <= 1);
        const QJsonArray tabs = saved.value(QStringLiteral("tabs")).toArray();
        QCOMPARE(tabs.size(), 1);
        QCOMPARE(tabs.first().toObject().value(QStringLiteral("window")).toInt(0), 0);
        QVERIFY(tabs.first().toObject().value(QStringLiteral("subtitles")).toString().endsWith(QStringLiteral("first.ass")));
    }

    void altF4InTheLastWindowQuits()
    {
        second->close();
        QTRY_VERIFY(!second);
        first()->requestActivate();
        QTRY_COMPARE(QGuiApplication::focusWindow(), first());
        QTest::keyClick(first(), Qt::Key_F4, Qt::AltModifier);
        QTRY_VERIFY(application->quitApproved());
        QTRY_VERIFY(!first()->isVisible());
    }

    void exitTakesAKeyInTheHotkeysSettingsAndItQuitsEveryWindow()
    {
        auto &hotkeys = application->hotkeys();
        QCOMPARE(hotkeys.accelOf(QStringLiteral("GLOBAL_QUIT"), 0), QString());
        hotkeys.beginOptions();
        hotkeys.search(QStringLiteral("Global Exit"));
        int position = -1;
        const QVariantList shown = hotkeys.rows();
        for (int i = 0; i < shown.size(); ++i)
            if (shown[i].toMap().value(QStringLiteral("text")).toString() == QLatin1String("Global Exit"))
                position = i;
        QVERIFY(position >= 0);
        QCOMPARE(shown[position].toMap().value(QStringLiteral("accel")).toString(), QString());
        hotkeys.select(position);
        hotkeys.optionsMap(QStringLiteral("Ctrl-Alt-Q"), 0, QStringLiteral("cancel"));
        hotkeys.commitOptions();
        QCOMPARE(hotkeys.accelOf(QStringLiteral("GLOBAL_QUIT"), 0), QStringLiteral("Ctrl-Alt-Q"));
        QVERIFY(QMetaObject::invokeMethod(second, "buildMenus"));
        QVERIFY(QMetaObject::invokeMethod(second, "buildPanelBodies"));
        QObject *exitItem = second->findChild<QObject *>(QStringLiteral("exitMenuItem"));
        QVERIFY(exitItem);
        QTRY_COMPARE(exitItem->property("keysText").toString(), QStringLiteral("Ctrl+Alt+Q"));

        edit(firstTab);
        edit(secondTab);
        second->requestActivate();
        QTRY_COMPARE(QGuiApplication::focusWindow(), second.get());
        QTest::keyClick(second, Qt::Key_Q, Qt::ControlModifier | Qt::AltModifier);
        QTRY_COMPARE(reviewed(second).size(), 2);
        QCOMPARE(application->closeKind(), QStringLiteral("quit"));
        QVERIFY(QMetaObject::invokeMethod(unsaved(second), "discardAll"));
        QTRY_VERIFY(application->quitApproved());
        QTRY_VERIFY(!first()->isVisible());
        QTRY_VERIFY(!second || !second->isVisible());
    }

    void quitFromAnyWindowReviewsEveryWindowOnce()
    {
        application->setSessionRestore(2);
        edit(firstTab);
        edit(secondTab);
        const int reviews = application->quitReviews();
        quitFrom(second);
        QTRY_COMPARE(reviewed(second).size(), 2);
        QCOMPARE(application->closeKind(), QStringLiteral("quit"));
        QCOMPARE(application->quitReviews(), reviews + 1);
        QVERIFY(reviewed(first()).isEmpty());
        QVERIFY(first()->isVisible());
        QVERIFY(QMetaObject::invokeMethod(unsaved(second), "discardAll"));
        QTRY_VERIFY(application->quitApproved());
        QTRY_VERIFY(!first()->isVisible());
        QTRY_VERIFY(!second->isVisible());
        tearDownAfterQuit();

        relaunch();
        QTRY_VERIFY((second = otherShellWindow(first())));
        QTRY_COMPARE(titles(shellId(second)), (QStringList{"second.ass*"}));
        QCOMPARE(titles(0), (QStringList{"first.ass*"}));
    }

    void closingTheFirstWindowHidesItAsTheHost()
    {
        application->activateShellWindow(0);
        edit(firstTab);
        first()->close();
        QTRY_COMPARE(reviewed(first()).size(), 1);
        QCOMPARE(application->closeKind(), QStringLiteral("window"));
        QVERIFY(QMetaObject::invokeMethod(unsaved(first()), "discardAll"));
        QTRY_VERIFY(!first()->isVisible());
        QVERIFY(QGuiApplication::focusWindow() != first());
        QAccessibleInterface *a11y = QAccessible::queryAccessibleInterface(first());
        QVERIFY(!a11y || a11y->state().invisible);
        QVERIFY(second->isVisible());
        QVERIFY(!application->quitApproved());
        QCOMPARE(application->workspace().activeWindow(), shellId(second));
        QCOMPARE(application->workspace().allTabs(), (std::vector{secondTab}));

        application->activateShellWindow(0);
        QCOMPARE(application->workspace().activeWindow(), shellId(second));
        application->addPage(false);
        QCOMPARE(application->workspace().tabs(shellId(second)).size(), 2u);
        QVERIFY(application->workspace().tabs(0).empty());
        QVERIFY(!first()->isVisible());
    }

    void aHiddenFirstWindowLeavesTheSessionAndTheLastVisibleWindowQuits()
    {
        hideFirst();
        application->setSessionRestore(2);
        const QJsonObject saved = saveSession(dir.filePath(QStringLiteral("hidden.hksession")));
        QVERIFY(saved.value(QStringLiteral("windows")).toArray().size() <= 1);
        QCOMPARE(saved.value(QStringLiteral("tabs")).toArray().size(), 1);
        QVERIFY(!saved.value(QStringLiteral("tabs")).toArray().first().toObject().contains(QStringLiteral("window")));

        second->close();
        QTRY_VERIFY(application->quitApproved());
        QTRY_VERIFY(!second->isVisible());
        for (QWindow *window : QGuiApplication::topLevelWindows())
            QVERIFY2(!window->isVisible(), qPrintable(window->title()));
        tearDownAfterQuit();

        relaunch();
        QTest::qWait(500);
        QVERIFY(!otherShellWindow(first()));
        QCOMPARE(titles(0), (QStringList{"second.ass*"}));
    }

    void aSessionOpenedLaterShowsTheFirstWindowWithItsFloatingPanels()
    {
        QVERIFY(dock(first(), "audioDock")->setProperty("isFloating", true));
        QWindow *floating = nullptr;
        QTRY_VERIFY((floating = floatingOf(first())));
        const QString twoWindows = dir.filePath(QStringLiteral("two.hksession"));
        QVERIFY(!saveSession(twoWindows).isEmpty());
        hideFirst();
        QVERIFY(!floating->isVisible());
        QVERIFY(!floatingOf(first()));

        loadSession(twoWindows);
        QTRY_VERIFY(first()->isVisible());
        QTRY_VERIFY(floatingOf(first()));
        QCOMPARE(titles(0), (QStringList{"first.ass*"}));
        QCOMPARE(titles(shellId(second)), (QStringList{"second.ass*"}));
    }

    void aFirstWindowHiddenWithAFloatingPanelStartsWholeAgain()
    {
        QTest::failOnWarning(QRegularExpression(QStringLiteral("of null")));
        QVERIFY(dock(first(), "audioDock")->setProperty("isFloating", true));
        QTRY_VERIFY(floatingOf(first()));
        hideFirst();
        auto *layout = first()->property("workspaceLayout").value<ui::WorkspaceLayoutController *>();
        layout->save();
        tearDownAfterQuit();

        relaunch();
        QWindow *floating = nullptr;
        QTRY_VERIFY((floating = floatingOf(first())));
        QVERIFY(dock(first(), "audioDock")->property("isFloating").toBool());
        QQuickItem *audio = floating->findChild<QQuickItem *>(QStringLiteral("audioPanel"));
        QVERIFY(audio);
        QTRY_VERIFY(audio->isVisible());
        for (const char *name : {"gridDock", "editorDock", "videoDock"})
            QVERIFY2(dock(first(), name)->property("isOpen").toBool(), name);
    }

    void theApiActsOnTheWindowLastUsed()
    {
        auto *api = application->apiHost();
        application->activateShellWindow(0);
        QVERIFY(api->setOpen("Log", true));
        QTRY_VERIFY(dock(first(), "logDock")->property("isOpen").toBool());
        QVERIFY(api->setOpen("Log", false));
        QTRY_VERIFY(!dock(first(), "logDock")->property("isOpen").toBool());

        hideFirst();
        QVERIFY(api->setOpen("Log", true));
        QTRY_VERIFY(dock(second, "logDock")->property("isOpen").toBool());
        QVERIFY(api->focus("Log"));
        QVERIFY(api->run("GLOBAL_SEARCH"));
        QTRY_VERIFY(dock(second, "searchDock")->property("isOpen").toBool());
        const auto panels = api->panels();
        QVERIFY(std::ranges::any_of(panels, [](const api::PanelState &p) { return p.id == "Log" && p.open; }));
        for (const char *name : {"logDock", "searchDock"})
            QVERIFY2(!dock(first(), name)->property("isOpen").toBool(), name);
        QVERIFY(!first()->isVisible());
        QVERIFY(!floatingOf(first()));
    }

    void aForwardedLaunchOpensInTheWindowLastUsed()
    {
        app::ForwardedLaunches forwarded(*application);
        forwarded.setWindow(first());
        hideFirst();
        const QString third = writeSubtitles(dir.filePath(QStringLiteral("third.ass")), "third", 640);
        forwarded.take({QStringList{third}, QString()});
        QTRY_COMPARE(titles(shellId(second)), (QStringList{"second.ass", "third.ass*"}));
        QVERIFY(application->workspace().tabs(0).empty());
        QVERIFY(!first()->isVisible());
    }

    void aTabDraggedOutOfEveryWindowOpensANewWindowHoldingIt()
    {
        sideBySide();
        const auto third = openTab(0, "third");
        application->selectTab(1);
        QCOMPARE(titles(0), (QStringList{"first.ass", "third.ass*"}));
        edit(third);
        auto *session = application->files().session(third);
        application::Selection selection = session->selection();
        selection.active = session->document().lines().front()->id;
        selection.selected = {*selection.active};
        session->setSelection(selection);
        application->scrollRestored();
        application->setTargetScroll(3);
        QVERIFY(QMetaObject::invokeMethod(first(), "applyPreset", Q_ARG(QVariant, QStringLiteral("Timing"))));
        const auto *before = first()->property("workspaceLayout").value<ui::WorkspaceLayoutController *>();
        QTRY_COMPARE(before->preset(), QStringLiteral("Timing"));
        QTRY_VERIFY(!dock(first(), "videoDock")->property("isOpen").toBool());
        application->selectTab(0);
        const QString firstPreset = before->preset();
        application->selectTab(1);
        QTRY_COMPARE(before->preset(), QStringLiteral("Timing"));
        QTRY_VERIFY(holdsItsLayoutMinimum(first()));
        const auto cursor = session->historyCursor();
        const auto revision = session->revision();
        const int reviews = application->quitReviews();
        QSignalSpy written(application.get(), &app::Application::documentWritten);
        QSignalSpy shown(application.get(), &app::Application::tabShown);

        const QSize dragged = first()->size();
        dragTab(first(), tabCentre(first(), 1), QPoint(1200, 120));
        QQuickWindow *opened = nullptr;
        QTRY_VERIFY((opened = newestShellWindow()) && opened != second);
        QTRY_VERIFY(opened->property("arrangementSettled").toBool());
        QCOMPARE(titles(shellId(opened)), (QStringList{"third.ass*"}));
        QCOMPARE(titles(0), (QStringList{"first.ass*"}));
        QCOMPARE(titles(1), (QStringList{"second.ass*"}));
        QCOMPARE(application->workspace().activeWindow(), shellId(opened));
        QCOMPARE(opened->width(), dragged.width());
        QVERIFY(opened->height() >= dragged.height());
        QCOMPARE(session->historyCursor(), cursor);
        QCOMPARE(session->revision(), revision);
        QCOMPARE(session->selection(), selection);
        QVERIFY(rows(shellId(opened)).front().toMap().value(QStringLiteral("modified")).toBool());
        QVERIFY(!shown.isEmpty());
        QCOMPARE(shown.last().first().toInt(), 3);
        QCOMPARE(editorText(opened), QStringLiteral("edited"));
        QTRY_COMPARE(opened->property("workspaceLayout").value<ui::WorkspaceLayoutController *>()->preset(),
                     QStringLiteral("Timing"));
        QTRY_COMPARE(before->preset(), firstPreset);
        QVERIFY(written.isEmpty());
        QCOMPARE(application->quitReviews(), reviews);
        QVERIFY(reviewed(first()).isEmpty());
    }

    void aTabDroppedOnAnotherWindowsBarLandsAtTheDropIndex()
    {
        sideBySide();
        const auto third = openTab(0, "third");
        openTab(1, "fourth");
        focus(0);
        dragTab(first(), tabCentre(first(), 1), tabCentre(second, 1) - QPoint(20, 0));
        QTRY_COMPARE(titles(1), (QStringList{"second.ass", "third.ass*", "fourth.ass"}));
        QCOMPARE(titles(0), (QStringList{"first.ass*"}));
        QCOMPARE(application->workspace().window(third), 1);
        QVERIFY(!newestShellWindow() || newestShellWindow() == second);
    }

    void aTabDroppedOverAWindowButOffItsBarStays()
    {
        sideBySide();
        openTab(0, "third");
        dragTab(first(), tabCentre(first(), 1), second->mapToGlobal(QPoint(150, 90)));
        QTest::qWait(300);
        QCOMPARE(titles(0), (QStringList{"first.ass", "third.ass*"}));
        QCOMPARE(titles(1), (QStringList{"second.ass*"}));
        QCOMPARE(newestShellWindow(), second.data());
    }

    void aTabDraggedOutAndBackOntoItsOwnBarReorders()
    {
        sideBySide();
        openTab(0, "third");
        const QPoint from = tabCentre(first(), 1);
        const QPoint back = tabCentre(first(), 0) - QPoint(20, 0);
        sendMouse(first(), QEvent::MouseButtonPress, from, Qt::LeftButton);
        for (int i = 1; i <= 8; ++i)
            sendMouse(first(), QEvent::MouseMove, from + QPoint(0, 10 * i), Qt::LeftButton);
        for (int i = 1; i <= 8; ++i)
            sendMouse(first(), QEvent::MouseMove, from + QPoint(0, 80) + (back - from - QPoint(0, 80)) * i / 8, Qt::LeftButton);
        sendMouse(first(), QEvent::MouseButtonRelease, back, Qt::NoButton);
        QTRY_COMPARE(titles(0), (QStringList{"third.ass*", "first.ass"}));
        QCOMPARE(newestShellWindow(), second.data());
    }

    void aTabDraggedSidewaysOntoTheBarOfAWindowBesideItMovesThere()
    {
        first()->setWindowStates(Qt::WindowNoState);
        first()->setGeometry(-770, 60, 790, 470);
        second->setGeometry(50, 60, 790, 470);
        QTRY_VERIFY(second->property("arrangementSettled").toBool());
        const auto third = openTab(0, "third");
        focus(0);
        QTRY_COMPARE(tabCentre(second, 0).y(), tabCentre(first(), 1).y());
        const QPoint from = tabCentre(first(), 1);
        const QPoint to = tabCentre(second, 0) + QPoint(20, 0);
        sendMouse(first(), QEvent::MouseButtonPress, from, Qt::LeftButton);
        for (int i = 1; i <= 16; ++i)
            sendMouse(first(), QEvent::MouseMove, from + (to - from) * i / 16, Qt::LeftButton);
        sendMouse(first(), QEvent::MouseButtonRelease, to, Qt::NoButton);
        QTRY_COMPARE(application->workspace().window(third), 1);
        QCOMPARE(titles(0), (QStringList{"first.ass*"}));
        QVERIFY(!newestShellWindow() || newestShellWindow() == second);
    }

    void aTabDraggedOutNearAScreenCornerOpensWholeOnThatScreen()
    {
        const QRect screen = QGuiApplication::primaryScreen()->availableGeometry();
        first()->setWindowStates(Qt::WindowNoState);
        first()->setGeometry(screen.left(), screen.top(), 800, 480);
        second->setGeometry(screen.right() + 400, screen.top(), 800, 480);
        QTRY_VERIFY(second->property("arrangementSettled").toBool());
        openTab(0, "third");
        const QPoint drop = screen.bottomRight() - QPoint(40, 40);
        dragTab(first(), tabCentre(first(), 1), drop);
        QQuickWindow *opened = nullptr;
        QTRY_VERIFY((opened = newestShellWindow()) && opened != second);
        QTRY_VERIFY(!opened->minimumSize().isEmpty());
        QTRY_VERIFY(opened->width() >= opened->minimumWidth() && opened->height() >= opened->minimumHeight());
        QTest::qWait(500);
        QCOMPARE(opened->frameGeometry().intersected(screen), opened->frameGeometry());
        QVERIFY(opened->frameGeometry().contains(drop));
    }

    void groupsByNearnessPutsTheLongestSharedEdgeFirstThenTheLargest()
    {
        const QRect row(0, 600, 1000, 100);
        QCOMPARE(ui::groupsByNearness(row, {QRect(601, 0, 399, 599), QRect(0, 0, 600, 599)}), (QList<int>{1, 0}));
        QCOMPARE(ui::groupsByNearness(row, {QRect(0, 0, 500, 599), QRect(500, 0, 500, 599)}), (QList<int>{0, 1}));
        const QRect column(800, 0, 200, 600);
        QCOMPARE(ui::groupsByNearness(column, {QRect(0, 0, 400, 600), QRect(0, 0, 799, 600)}), (QList<int>{1, 0}));
        QCOMPARE(ui::groupsByNearness(column, {QRect(0, 0, 100, 100), QRect(0, 700, 300, 300), QRect(0, 0, 799, 50)}),
                 (QList<int>{2, 1, 0}));
        QCOMPARE(ui::groupsByNearness(column, {QRect(0, 0, 100, 100), QRect(0, 700, 100, 100)}), (QList<int>{0, 1}));
        QCOMPARE(ui::groupsByNearness(column, {}), QList<int>{});
    }

    void wholeOnScreensMovesAFrameWholeOntoTheScreenItMostlyOverlaps()
    {
        const QRect left(0, 0, 1600, 1000);
        const QRect right(1600, 0, 1600, 1000);
        const QRect fallback(0, 0, 1024, 768);
        QCOMPARE(ui::wholeOnScreens(QRect(100, 100, 800, 600), {left, right}, fallback), QRect(100, 100, 800, 600));
        QCOMPARE(ui::wholeOnScreens(QRect(1473, 40, 1280, 800), {left}, fallback), QRect(320, 40, 1280, 800));
        QCOMPARE(ui::wholeOnScreens(QRect(1400, 40, 800, 600), {left, right}, fallback), QRect(1600, 40, 800, 600));
        QCOMPARE(ui::wholeOnScreens(QRect(5000, 40, 1280, 800), {left}, fallback), QRect(0, 0, 1024, 768));
        QCOMPARE(ui::wholeOnScreens(QRect(-100, 900, 2000, 1200), {left}, fallback), QRect(0, 0, 1600, 1000));
    }

    void wholeOnScreenAtMovesAFrameWholeOntoTheScreenHoldingThePoint()
    {
        const QRect primary(0, 0, 1024, 768);
        const QRect second(1024, 0, 1024, 768);
        const QList<QRect> both{primary, second};
        QCOMPARE(ui::wholeOnScreenAt(QRect(870, 580, 877, 720), QPoint(900, 600), both, primary), QRect(147, 48, 877, 720));
        QCOMPARE(ui::wholeOnScreenAt(QRect(100, 40, 800, 600), QPoint(130, 60), both, primary), QRect(100, 40, 800, 600));
        QCOMPARE(ui::wholeOnScreenAt(QRect(1000, 100, 800, 600), QPoint(1100, 150), both, primary), QRect(1024, 100, 800, 600));
        QCOMPARE(ui::wholeOnScreenAt(QRect(100, 100, 2000, 1000), QPoint(200, 200), both, primary), QRect(0, 0, 1024, 768));
        QCOMPARE(ui::wholeOnScreenAt(QRect(5000, 40, 800, 600), QPoint(5050, 50), both, primary), QRect(224, 40, 800, 600));
    }

    void mostlyOnScreensKeepsAFrameHalfOnTheScreensAndMovesAMostlyGoneOne()
    {
        const QRect left(0, 0, 1600, 1000);
        const QRect fallback(0, 0, 1024, 768);
        QCOMPARE(ui::mostlyOnScreens(QRect(30, 60, 1700, 650), {left}, fallback), QRect(30, 60, 1700, 650));
        QCOMPARE(ui::mostlyOnScreens(QRect(1000, 60, 1200, 650), {left}, fallback), QRect(1000, 60, 1200, 650));
        QCOMPARE(ui::mostlyOnScreens(QRect(1473, 40, 1280, 800), {left}, fallback), QRect(320, 40, 1280, 800));
        QCOMPARE(ui::mostlyOnScreens(QRect(5000, 40, 1280, 800), {left}, fallback), QRect(0, 0, 1024, 768));
    }

    void theMoveCommandsWorkFromTheTabMenuAndTheirHotkeys()
    {
        const auto third = openTab(0, "third");
        QObject *menu = first()->findChild<QObject *>(QStringLiteral("documentTabMenu"));
        QVERIFY(QMetaObject::invokeMethod(item(first(), "documentTabBar"), "openTabMenu", Q_ARG(QVariant, 1),
                                          Q_ARG(QVariant, QVariant::fromValue(tab(first(), 1))),
                                          Q_ARG(QVariant, 0), Q_ARG(QVariant, 0)));
        QTRY_VERIFY(menu->property("visible").toBool());
        QObject *moveMenu = menu->findChild<QObject *>(QStringLiteral("moveTabToWindowMenu"));
        QVERIFY(moveMenu->property("enabled").toBool());
        QCOMPARE(menuTitles(moveMenu), (QStringList{"second.ass"}));
        QObject *toSecond = moveMenu->findChild<QObject *>(QStringLiteral("moveTabToWindow0"));
        QVERIFY(QMetaObject::invokeMethod(toSecond, "triggered"));
        QTRY_COMPARE(titles(1), (QStringList{"second.ass", "third.ass*"}));

        QVariant ran;
        focus(1);
        QVERIFY(QMetaObject::invokeMethod(second, "globalHotkey", Q_RETURN_ARG(QVariant, ran),
                                          Q_ARG(QVariant, QStringLiteral("GLOBAL_MOVE_TAB_TO_NEW_WINDOW"))));
        QVERIFY(ran.toBool());
        QQuickWindow *opened = nullptr;
        QTRY_VERIFY((opened = newestShellWindow()) && opened != second);
        QTRY_COMPARE(titles(shellId(opened)), (QStringList{"third.ass*"}));
        QCOMPARE(titles(1), (QStringList{"second.ass*"}));

        QTRY_VERIFY(opened->property("arrangementSettled").toBool());
        focus(opened);
        QVERIFY(QMetaObject::invokeMethod(opened, "globalHotkey", Q_RETURN_ARG(QVariant, ran),
                                          Q_ARG(QVariant, QStringLiteral("GLOBAL_MOVE_TAB_TO_WINDOW"))));
        QObject *popup = opened->findChild<QObject *>(QStringLiteral("moveTabToWindowPopup"));
        QTRY_VERIFY(popup->property("visible").toBool());
        QCOMPARE(menuTitles(popup), (QStringList{"first.ass", "second.ass"}));
        QVERIFY(QMetaObject::invokeMethod(popup->findChild<QObject *>(QStringLiteral("moveTabToWindow0")), "triggered"));
        QTRY_COMPARE(titles(0), (QStringList{"first.ass", "third.ass*"}));
        QTRY_VERIFY(!opened->isVisible());
        QCOMPARE(application->workspace().window(third), 0);
    }

    void theMoveCommandsAreReachableByKeyboardWithAccessibleNames()
    {
        QAccessible::setActive(true);
        const auto inactive = qScopeGuard([] { QAccessible::setActive(false); });
        openTab(0, "third");
        QQuickItem *current = tab(first(), 1);
        QVERIFY(current);
        current->forceActiveFocus(Qt::TabFocusReason);
        QTRY_VERIFY(current->hasActiveFocus());
        QTest::keyClick(first(), Qt::Key_Menu);
        QObject *menu = first()->findChild<QObject *>(QStringLiteral("documentTabMenu"));
        QTRY_VERIFY(menu->property("opened").toBool());
        const auto highlight = [&](QObject *in, const std::function<bool(QQuickItem *)> &wanted) -> QQuickItem * {
            for (int i = 0; i < 30; ++i) {
                QQuickItem *at = nullptr;
                QMetaObject::invokeMethod(in, "itemAt", Q_RETURN_ARG(QQuickItem *, at),
                                          Q_ARG(int, in->property("currentIndex").toInt()));
                if (at && wanted(at))
                    return at;
                QTest::keyClick(first(), Qt::Key_Down);
            }
            return nullptr;
        };
        const auto name = [](QQuickItem *row) { return QAccessible::queryAccessibleInterface(row)->text(QAccessible::Name); };
        QQuickItem *toNew = highlight(menu, [](QQuickItem *row) { return row->objectName() == u"tabMenuMoveToNewWindow"; });
        QVERIFY(toNew);
        QCOMPARE(name(toNew), QStringLiteral("Move tab to new window"));
        QObject *sub = menu->findChild<QObject *>(QStringLiteral("moveTabToWindowMenu"));
        QQuickItem *toWindow = highlight(menu, [&](QQuickItem *row) { return row->property("subMenu").value<QObject *>() == sub; });
        QVERIFY(toWindow);
        QCOMPARE(name(toWindow), QStringLiteral("Move tab to window"));
        QTest::keyClick(first(), Qt::Key_Right);
        QTRY_VERIFY(sub->property("opened").toBool());
        QQuickItem *row = highlight(sub, [](QQuickItem *r) { return r->objectName() == u"moveTabToWindow0"; });
        QVERIFY(row);
        QCOMPARE(name(row), QStringLiteral("second.ass"));
        QTest::keyClick(first(), Qt::Key_Return);
        QTRY_COMPARE(titles(1), (QStringList{"second.ass", "third.ass*"}));
    }

    void movingAWindowsLastTabAwayClosesIt()
    {
        QVERIFY(application->moveTab(secondTab.value, 0, 0));
        QTRY_VERIFY(!second);
        QCOMPARE(titles(0), (QStringList{"second.ass*", "first.ass"}));
        QVERIFY(first()->isVisible());

        QVERIFY(application->moveTabToNewWindow(firstTab.value, {}, false));
        QQuickWindow *opened = nullptr;
        QTRY_VERIFY((opened = newestShellWindow()));
        QVERIFY(application->moveTab(secondTab.value, shellId(opened), -1));
        QTRY_VERIFY(!first()->isVisible());
        QCOMPARE(titles(shellId(opened)), (QStringList{"first.ass", "second.ass*"}));
        QVERIFY(!application->quitApproved());
    }

    void aTabMovesToANewWindowAfterAnotherWindowClosedWithAccessibilityOn()
    {
        const auto inactive = qScopeGuard([] { QAccessible::setActive(false); });
        const std::function<int(QAccessibleInterface *)> read = [&](QAccessibleInterface *node) {
            if (!node || !node->isValid())
                return 0;
            (void)node->text(QAccessible::Name);
            (void)node->rect();
            int count = 1;
            for (int i = 0; i < node->childCount(); ++i)
                count += read(node->child(i));
            return count;
        };
        const auto readEveryWindow = [&] {
            int count = 0;
            for (QWindow *window : QGuiApplication::topLevelWindows())
                if (window->isVisible())
                    count += read(QAccessible::queryAccessibleInterface(window));
            return count;
        };

        const auto third = openTab(0, "third");
        edit(secondTab);
        QPointer<QQuickWindow> closing = second;
        closeDiscarding(closing);
        QTRY_VERIFY(!closing);
        QAccessible::setActive(true);
        QVERIFY(readEveryWindow() > 0);

        application->selectTab(1);
        QTRY_VERIFY(target() == third);
        QVariant ran;
        QVERIFY(QMetaObject::invokeMethod(first(), "globalHotkey", Q_RETURN_ARG(QVariant, ran),
                                          Q_ARG(QVariant, QStringLiteral("GLOBAL_MOVE_TAB_TO_NEW_WINDOW"))));
        QVERIFY(ran.toBool());
        QQuickWindow *opened = nullptr;
        QTRY_VERIFY((opened = newestShellWindow()) && opened != first());
        QTRY_VERIFY(opened->property("arrangementSettled").toBool());
        QCOMPARE(titles(shellId(opened)), (QStringList{"third.ass*"}));
        QCOMPARE(titles(0).size(), 1);
        for (int i = 0; i < 4; ++i) {
            QVERIFY(readEveryWindow() > 0);
            QTest::qWait(250);
        }
        QCOMPARE(wiring->take(), QStringList());
    }

    void collectFontsChecksTheActiveWindowsTabAndGoesToItsLineInItsWindow()
    {
        const auto openWith = [&](int window, const char *name, const char *font) -> std::optional<application::DocumentId> {
            focus(window);
            const QByteArray more = QByteArray("Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\fn") + font + "}b\n";
            const QString path = writeSubtitles(dir.filePath(QLatin1String(name) + u".ass"), name, 640, more.constData());
            if (!application->openFile(path))
                return std::nullopt;
            const QVariantList tabs = application->windowTabs(window);
            for (int i = 0; i < tabs.size(); ++i)
                if (tabs[i].toMap().value(QStringLiteral("title")).toString() == QLatin1String(name) + u".ass") {
                    application->selectTab(i);
                    return application::DocumentId{tabs[i].toMap().value(QStringLiteral("id")).toULongLong()};
                }
            return std::nullopt;
        };
        QVERIFY(openWith(0, "collect-one", "FirstOnly"));
        const auto two = openWith(1, "collect-two", "SecondOnly");
        QVERIFY(two);
        QVERIFY(target() == two);
        auto fonts = std::make_unique<testing::FakeFonts>();
        fonts->faces = {{"Arial"}, {"FirstOnly"}, {"SecondOnly"}};
        auto &collector = application->fontCollector();
        collector.setFontService(std::move(fonts));
        collector.open();
        collector.changeOptions(int(application::CollectorAction::Check), false);
        QVERIFY(collector.start(QString(), false).isEmpty());
        QVERIFY(collector.waitIdle());
        QStringList families;
        for (const QVariant &row : collector.rows())
            families << row.toMap().value(QStringLiteral("family")).toString();
        const int secondOnly = int(families.indexOf(QStringLiteral("SecondOnly")));
        QVERIFY2(families.size() == 2 && secondOnly >= 0 && families.contains(QStringLiteral("Arial")),
                 qPrintable(families.join(u',')));

        focus(0);
        collector.chooseRow(secondOnly);
        QTRY_COMPARE(application->workspace().activeWindow(), 1);
        QVERIFY(target() == two);
        QTRY_COMPARE(QGuiApplication::focusWindow(), second.data());
        const auto *session = application->files().session(*two);
        QVERIFY(session);
        QCOMPARE(session->selection().active, session->document().lines()[1]->id);
        collector.close();
    }
};

HIKARI_QTEST_MAIN_IN_PARTS(ShellWindowsTest)
#include "shell_windows_tests.moc"
