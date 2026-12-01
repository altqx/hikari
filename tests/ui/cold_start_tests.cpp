#include "hikari/app/application.h"
#include "docking.h"

#include <QElapsedTimer>
#include <QFile>
#include <QJSValue>
#include <QQmlApplicationEngine>
#include <QQmlProperty>
#include <QQuickItem>
#include <QQuickWindow>
#include <QTemporaryDir>
#include <QTimer>
#include <QtQml/qqmlextensionplugin.h>
#include <QtTest>
#include <private/qqmlmetatype_p.h>

#ifdef _WIN32
#include <windows.h>
#endif

#include <algorithm>
#include <functional>
#include <memory>
#include <utility>

Q_IMPORT_QML_PLUGIN(Hikari_UiPlugin)

using namespace hikari;

namespace {

class Heartbeat {
    QTimer timer;
    QElapsedTimer clock;
    qint64 last = 0;

public:
    qint64 longest = 0;
    qint64 longestFrom = 0;

    Heartbeat()
    {
        timer.setInterval(10);
        QObject::connect(&timer, &QTimer::timeout, [this] {
            const qint64 now = clock.elapsed();
            if (now - last > longest) {
                longest = now - last;
                longestFrom = last;
            }
            last = now;
        });
        clock.start();
        timer.start();
    }
};

class FirstFrame : public QObject {
    Q_OBJECT
    std::function<void()> atTheFirstFrame;

public:
    bool seen = false;

    FirstFrame(QObject *window, std::function<void()> check)
        : atTheFirstFrame(std::move(check))
    {
        QQmlProperty(window, QStringLiteral("framed")).connectNotifySignal(this, SLOT(framed()));
    }

private slots:
    void framed()
    {
        if (!std::exchange(seen, true))
            atTheFirstFrame();
    }
};

bool mediaBackendLoaded()
{
#ifdef _WIN32
    for (const wchar_t *name : {L"ffmpegmediaplugin.dll", L"ffmpegmediaplugind.dll", L"windowsmediaplugin.dll"})
        if (GetModuleHandleW(name))
            return true;
    return false;
#else
    QFile maps(QStringLiteral("/proc/self/maps"));
    if (!maps.open(QIODevice::ReadOnly))
        return false;
    return maps.readAll().contains("mediaplugin");
#endif
}

}

class ColdStartTests : public QObject {
    Q_OBJECT

    std::unique_ptr<QTemporaryDir> dir;
    std::unique_ptr<app::Application> application;
    std::unique_ptr<QQmlApplicationEngine> engine;
    QQuickWindow *window = nullptr;

    void load(bool gettingStarted = false)
    {
        dir = std::make_unique<QTemporaryDir>();
        QVERIFY(dir->isValid());
        app::Application::Options options;
        options.settingsFile = dir->filePath(QStringLiteral("settings.toml"));
        options.recoveryDir = dir->filePath(QStringLiteral("Recovery"));
        options.spellingBackend = {};
        options.gettingStarted = gettingStarted;
        application = std::make_unique<app::Application>(options);
        engine = std::make_unique<QQmlApplicationEngine>();
        hikari::ui::attachDocking(*engine);
        engine->setInitialProperties(application->qmlProperties());
        engine->loadFromModule("Hikari.Ui", "Main");
        QVERIFY(!engine->rootObjects().isEmpty());
        window = qobject_cast<QQuickWindow *>(engine->rootObjects().first());
        QVERIFY(window);
    }
    void start()
    {
        load();
        QVERIFY(QTest::qWaitForWindowExposed(window));
    }
    QQuickWindow *gettingStarted() const
    {
        auto *dialog = window->findChild<QQuickWindow *>(QStringLiteral("gettingStartedDialog"));
        return dialog && dialog->isVisible() ? dialog : nullptr;
    }
    QList<QObject *> titleBarMenus() const
    {
        QList<QObject *> menus;
        auto *bar = window->findChild<QObject *>(QStringLiteral("appMenus"));
        const int count = bar ? bar->property("count").toInt() : 0;
        for (int i = 0; i < count; ++i) {
            QQuickItem *title = nullptr;
            QMetaObject::invokeMethod(bar, "itemAt", Q_RETURN_ARG(QQuickItem *, title), Q_ARG(int, i));
            menus << title->property("menu").value<QObject *>();
        }
        return menus;
    }
    bool titleBarMenusPrepared() const
    {
        const QList<QObject *> menus = titleBarMenus();
        return !menus.isEmpty() && std::ranges::all_of(menus, [](const QObject *menu) {
            return menu->property("lazyItems").value<QObject *>() != nullptr;
        });
    }
    QVariantMap commandPlaces() const
    {
        QVariant places;
        if (!QMetaObject::invokeMethod(window, "commandMenus", Q_RETURN_ARG(QVariant, places)))
            return {};
        return places.canConvert<QJSValue>() ? places.value<QJSValue>().toVariant().toMap() : places.toMap();
    }
    static bool isMenuRow(const QObject *object)
    {
        for (const QMetaObject *type = object->metaObject(); type; type = type->superClass())
            if (QByteArrayView(type->className()).startsWith("ShellMenuItem_QMLTYPE"))
                return true;
        return false;
    }
    static bool drawn(const QObject *row)
    {
        const auto *content = row->property("contentItem").value<QQuickItem *>();
        return content && content->property("item").value<QObject *>();
    }
    static bool inUnopenedMenu(const QObject *row)
    {
        const auto *menu = row->property("menu").value<QObject *>();
        return menu && menu->property("hasOpened") == false;
    }

private slots:
    void cleanup()
    {
        engine.reset();
        application.reset();
        dir.reset();
        window = nullptr;
    }

    void theMediaBackendWaitsForTheOutputList()
    {
#if !defined(_WIN32) && !defined(Q_OS_LINUX)
        QSKIP("loaded modules are read from /proc or the Windows loader");
#endif
        QVERIFY(!mediaBackendLoaded());
        start();
        QTest::qWait(2000);
        QVERIFY2(!mediaBackendLoaded(), "Qt Multimedia's backend loaded before any media or output list");
        QCOMPARE(application->audioOutputName(), QStringLiteral("System default"));

        application->audioOutputMenu();
        QVERIFY2(mediaBackendLoaded(), "listing the outputs did not load a backend, so the check above proves nothing");
    }

    void gettingStartedOpensAfterTheFirstFrame()
    {
        load(true);
        QVERIFY(application->gettingStartedDue());
        bool openBeforeTheFrame = false;
        FirstFrame firstFrame(window, [&] { openBeforeTheFrame = gettingStarted() != nullptr; });
        QTRY_VERIFY(firstFrame.seen);
        QVERIFY2(!openBeforeTheFrame, "the setup opened before the main window's first frame");
        QTRY_VERIFY(gettingStarted());
    }

    void theCommandPalettesFirstOpenBuildsNoMenu()
    {
        start();
        auto *quickOpen = window->findChild<QObject *>(QStringLiteral("quickOpen"));
        QVERIFY(quickOpen);
        QTRY_VERIFY2(titleBarMenusPrepared(), "the title bar menus' rows are made at idle after the first frame");
        Heartbeat beat;
        QElapsedTimer opening;
        opening.start();
        QVERIFY(QMetaObject::invokeMethod(quickOpen, "open", Q_ARG(QVariant, QStringLiteral(">"))));
        const qint64 opened = opening.elapsed();
        QTest::qWait(500);
        qInfo("the command palette's first open took %lld ms; the longest main-thread block was %lld ms",
              static_cast<long long>(opened), static_cast<long long>(beat.longest));
        QVERIFY2(opened < 100, qPrintable(QString::number(opened)));
        for (QObject *menu : titleBarMenus())
            QVERIFY2(menu->property("count").toInt() == 0, qPrintable(menu->property("title").toString()));
    }

    void thePalettesPlacesAreTheSameWithTheMenusBuilt()
    {
        start();
        const QVariantMap unbuilt = commandPlaces();
        QVERIFY(unbuilt.size() > 100);
        for (QObject *menu : titleBarMenus())
            QVERIFY2(menu->property("count").toInt() == 0, qPrintable(menu->property("title").toString()));

        QVERIFY(QMetaObject::invokeMethod(window, "buildMenus"));
        for (QObject *menu : titleBarMenus())
            QVERIFY2(menu->property("count").toInt() > 0, qPrintable(menu->property("title").toString()));
        const QVariantMap built = commandPlaces();
        for (auto it = built.begin(); it != built.end(); ++it)
            QVERIFY2(unbuilt.value(it.key()) == it.value(),
                     qPrintable(it.key() + QStringLiteral(": ") + it.value().toStringList().join(QStringLiteral(" | ")) +
                                QStringLiteral(" vs ") + unbuilt.value(it.key()).toStringList().join(QStringLiteral(" | "))));
        QCOMPARE(unbuilt.keys(), built.keys());
    }

    void kddwViewsAreCompiledAtBuildTime()
    {
        const QStringList views{QStringLiteral("ClassicIndicator"), QStringLiteral("ClassicIndicatorsOverlay"),
                                QStringLiteral("DockWidget"), QStringLiteral("DropArea"),
                                QStringLiteral("FloatingWindow"), QStringLiteral("Group"),
                                QStringLiteral("MDIResizeHandlerHelper"), QStringLiteral("RubberBand"),
                                QStringLiteral("Separator"), QStringLiteral("TabBar"), QStringLiteral("TabBarBase"),
                                QStringLiteral("TitleBar"), QStringLiteral("TitleBarBase"),
                                QStringLiteral("TitleBarButton")};
        for (const QString &view : views) {
            const QUrl url(QStringLiteral("qrc:/kddockwidgets/qtquick/views/qml/%1.qml").arg(view));
            QVERIFY2(QFile::exists(QStringLiteral(":") + url.path()), qPrintable(url.toString()));
            auto status = QQmlMetaType::CachedUnitLookupError::NoError;
            QVERIFY2(QQmlMetaType::findCachedCompilationUnit(url, QQmlMetaType::AcceptUntyped, &status),
                     qPrintable(url.toString()));
        }
    }

    void theLongestStartBlockIsReported()
    {
        Heartbeat beat;
        QElapsedTimer loading;
        loading.start();
        load(true);
        const qint64 loaded = loading.elapsed();
        QTRY_VERIFY(gettingStarted());
        QTest::qWait(1500);
        qInfo("loading Main took %lld ms; the longest main-thread block was %lld ms, from %lld ms",
              static_cast<long long>(loaded), static_cast<long long>(beat.longest), static_cast<long long>(beat.longestFrom));
    }

    void titleBarMenusWaitForTheirFirstOpen()
    {
        start();
        const QList<QObject *> menus = titleBarMenus();
        QCOMPARE(menus.size(), 8);
        for (QObject *menu : menus)
            QVERIFY2(menu->property("count").toInt() == 0, qPrintable(menu->property("title").toString()));

        QVERIFY(QMetaObject::invokeMethod(window, "runGlobalHotkey", Q_ARG(QVariant, QStringLiteral("GLOBAL_ABOUT"))));
        QTRY_VERIFY(window->findChild<QQuickWindow *>(QStringLiteral("aboutDialog")));
        QTRY_VERIFY(window->findChild<QQuickWindow *>(QStringLiteral("aboutDialog"))->isVisible());
        for (QObject *menu : menus)
            QCOMPARE(menu->property("count").toInt(), 0);

        QVERIFY(QMetaObject::invokeMethod(menus.first(), "open"));
        QTRY_VERIFY(menus.first()->property("count").toInt() > 0);
        QVERIFY(window->findChild<QObject *>(QStringLiteral("openFolderMenuItem")));
    }

    void menuRowsDrawOnTheirMenusFirstOpen()
    {
        load();
        auto *menu = window->findChild<QObject *>(QStringLiteral("gridMenu"));
        QVERIFY(menu);
        int gridRowsAtTheFirstFrame = -1;
        FirstFrame firstFrame(window, [&] { gridRowsAtTheFirstFrame = menu->property("count").toInt(); });
        QVERIFY(QTest::qWaitForWindowExposed(window));
        QTRY_VERIFY(firstFrame.seen);
        QCOMPARE(gridRowsAtTheFirstFrame, 0);
        QTRY_VERIFY2(menu->property("count").toInt() > 30, "the grid menu is built after the first frame");

        const QList<QObject *> everything = window->findChildren<QObject *>();
        qInfo("%lld objects at start", static_cast<long long>(everything.size()));
        QList<QObject *> waiting;
        for (QObject *object : everything)
            if (isMenuRow(object) && inUnopenedMenu(object))
                waiting << object;
        QVERIFY2(waiting.size() > 100, qPrintable(QString::number(waiting.size())));
        for (QObject *row : waiting)
            QVERIFY2(!drawn(row), qPrintable(row->property("text").toString()));
        for (const char *name : {"videoContextMenu", "audioMoreMenu", "lineTextMenu"}) {
            auto *lazy = window->findChild<QObject *>(QLatin1StringView(name));
            QVERIFY2(lazy && lazy->property("count").toInt() == 0, name);
        }

        QVERIFY(menu->property("hasOpened") == false);
        QElapsedTimer opening;
        opening.start();
        QVERIFY(QMetaObject::invokeMethod(menu, "open"));
        qInfo("gridMenu's first open held the window for %lld ms", static_cast<long long>(opening.elapsed()));
        QTRY_VERIFY(menu->property("opened").toBool());
        const int rows = menu->property("count").toInt();
        QVERIFY2(rows > 30, qPrintable(QString::number(rows)));
        for (int i = 0; i < rows; ++i) {
            QQuickItem *row = nullptr;
            QVERIFY(QMetaObject::invokeMethod(menu, "itemAt", Q_RETURN_ARG(QQuickItem *, row), Q_ARG(int, i)));
            if (row && isMenuRow(row))
                QVERIFY2(drawn(row), qPrintable(row->property("text").toString()));
        }
        QVERIFY(QMetaObject::invokeMethod(menu, "close"));
    }
};

QTEST_MAIN(ColdStartTests)
#include "cold_start_tests.moc"
