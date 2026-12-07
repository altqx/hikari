#include "hikari/app/ai_features.h"
#include "hikari/app/ai_mcp.h"
#include "hikari/app/ai_settings.h"
#include "hikari/app/application.h"
#include "hikari/app/forwarded_launches.h"
#include "hikari/app/main_incubation.h"
#include "docking.h"
#include "settings_store.h"
#include "workspace_layout.h"

#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QFileInfo>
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
#include <atomic>
#include <functional>
#include <latch>
#include <memory>
#include <thread>
#include <utility>
#include <vector>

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

QString writeAss(const QString &path)
{
    QFile file(path);
    if (!file.open(QIODevice::WriteOnly))
        return {};
    file.write("[Script Info]\nScriptType: v4.00+\n"
               "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
               "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,forwarded\n");
    return path;
}

QStringList objectNamesIn(const QObject *root)
{
    QStringList names;
    for (const QObject *object : root->findChildren<QObject *>())
        if (!object->objectName().isEmpty())
            names << object->objectName();
    names.sort();
    return names;
}

QStringList only(QStringList names, const QStringList &other)
{
    for (const QString &name : other)
        names.removeOne(name);
    return names;
}

void namesAtFirstFrame(QQuickWindow &window, QStringList &names)
{
    QObject::connect(
        &window, &QQuickWindow::frameSwapped, &window, [&window, &names] { names = objectNamesIn(&window); },
        static_cast<Qt::ConnectionType>(Qt::QueuedConnection | Qt::SingleShotConnection));
}

QStringList loadersStillLoading(const QObject *root)
{
    QStringList loading;
    for (const QObject *object : root->findChildren<QObject *>())
        if (object->inherits("QQuickLoader") && object->property("status").toInt() == 2)
            loading << object->objectName();
    return loading;
}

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
    std::unique_ptr<app::MainIncubation> incubation;
    QQuickWindow *window = nullptr;

    void prepare(bool gettingStarted = false, const std::function<void(app::Application::Options &)> &adjust = {})
    {
        dir = std::make_unique<QTemporaryDir>();
        QVERIFY(dir->isValid());
        open(gettingStarted, adjust);
    }
    void reopen(bool gettingStarted)
    {
        engine.reset();
        application.reset();
        window = nullptr;
        open(gettingStarted, {});
    }
    void open(bool gettingStarted, const std::function<void(app::Application::Options &)> &adjust)
    {
        app::Application::Options options;
        options.settingsFile = dir->filePath(QStringLiteral("settings.toml"));
        options.recoveryDir = dir->filePath(QStringLiteral("Recovery"));
        options.spellingBackend = {};
        options.gettingStarted = gettingStarted;
        if (adjust)
            adjust(options);
        application = std::make_unique<app::Application>(options);
        engine = std::make_unique<QQmlApplicationEngine>();
        hikari::ui::attachDocking(*engine);
    }
    void load(bool gettingStarted = false)
    {
        prepare(gettingStarted);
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
    void incubate(app::MainIncubation::Hooks hooks)
    {
        hooks.complete = [this, complete = std::move(hooks.complete)](QQuickWindow &built) {
            window = &built;
            if (complete)
                complete(built);
        };
        incubation = std::make_unique<app::MainIncubation>(*engine, application->qmlProperties(), std::move(hooks));
        incubation->start();
        QTRY_VERIFY_WITH_TIMEOUT(incubation->window(), 30000);
    }
    QStringList titles() const
    {
        QStringList out;
        for (const QVariant &tab : application->tabs())
            out << tab.toMap().value(QStringLiteral("title")).toString();
        return out;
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
    static QStringList menuRows(QObject *menu)
    {
        QStringList rows;
        const int count = menu ? menu->property("count").toInt() : 0;
        for (int i = 0; i < count; ++i) {
            QQuickItem *row = nullptr;
            QMetaObject::invokeMethod(menu, "itemAt", Q_RETURN_ARG(QQuickItem *, row), Q_ARG(int, i));
            rows << (row->inherits("QQuickMenuSeparator") ? QStringLiteral("-") : row->property("text").toString());
        }
        return rows;
    }

private slots:
    void cleanup()
    {
        incubation.reset();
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
        QTRY_VERIFY2(mediaBackendLoaded(), "listing the outputs did not load a backend, so the check above proves nothing");
    }

    void gettingStartedListsNoAudioDevicesBeforeItsSoundRow()
    {
        int listings = 0, watches = 0;
        struct CountingDevices final : application::AudioDevicesPort {
            int &listings;
            int &watches;
            CountingDevices(int &l, int &w) : listings(l), watches(w) {}
            std::vector<application::SystemOutputDevice> outputs() const override
            {
                ++listings;
                return {{"dev-speakers", "Speakers", true}};
            }
            void setChangedCallback(std::function<void()> changed) override { watches += changed ? 1 : 0; }
        };
        prepare(true, [&](app::Application::Options &options) {
            options.makeAudioDevices = [&] { return std::make_unique<CountingDevices>(listings, watches); };
        });
        engine->setInitialProperties(application->qmlProperties());
        engine->loadFromModule("Hikari.Ui", "Main");
        QVERIFY(!engine->rootObjects().isEmpty());
        window = qobject_cast<QQuickWindow *>(engine->rootObjects().first());
        QTRY_VERIFY(gettingStarted());
        QTest::qWait(500);
        QCOMPARE(listings, 0);
        QCOMPARE(watches, 0);
        application->openSettingsDialog();
        QCOMPARE(listings, 0);

        QObject *setup = gettingStarted();
        const int media = setup->property("pages").toStringList().indexOf(QStringLiteral("media"));
        QVERIFY(media > 0);
        QVERIFY(QMetaObject::invokeMethod(setup, "goTo", Q_ARG(QVariant, media)));
        QTRY_COMPARE(setup->property("outputDevices").toStringList(),
                     (QStringList{QStringLiteral("System default"), QStringLiteral("Speakers")}));
        QVERIFY(listings > 0);
        QCOMPARE(watches, 1);
        QCOMPARE(setup->property("values").toMap().value(QStringLiteral("audio.outputDevice")).toInt(), 0);
    }

    void settingsStaysResponsiveWhileTheFirstDeviceListingIsStuck()
    {
        struct StuckFirstListing final : application::AudioDevicesPort {
            std::shared_ptr<std::latch> release = std::make_shared<std::latch>(1);
            std::shared_ptr<std::atomic<int>> listings = std::make_shared<std::atomic<int>>(0);
            std::vector<application::SystemOutputDevice> outputs() const override
            {
                if (listings->fetch_add(1) == 0)
                    release->wait();
                return {{"dev-speakers", "Speakers", true}, {"dev-headset", "Headset", false}};
            }
            void setChangedCallback(std::function<void()>) override {}
        };
        auto stuck = std::make_shared<StuckFirstListing>();
        std::vector<std::thread> threads;
        const auto joinAll = qScopeGuard([&] {
            if (!stuck->release->try_wait())
                stuck->release->count_down();
            for (auto &t : threads)
                t.join();
        });
        prepare(false, [&](app::Application::Options &options) {
            options.makeAudioDevices = [&] {
                auto listed = std::make_unique<StuckFirstListing>();
                listed->release->count_down();
                return std::make_unique<application::FirstListingInBackground>(
                    std::move(listed), [stuck] { return stuck->outputs(); },
                    [&](std::function<void()> work) { threads.emplace_back(std::move(work)); },
                    [](std::function<void()> task) {
                        QMetaObject::invokeMethod(QCoreApplication::instance(), std::move(task), Qt::QueuedConnection);
                    });
            };
        });
        engine->setInitialProperties(application->qmlProperties());
        engine->loadFromModule("Hikari.Ui", "Main");
        QVERIFY(!engine->rootObjects().isEmpty());
        window = qobject_cast<QQuickWindow *>(engine->rootObjects().first());
        QVariant made;
        QVERIFY(QMetaObject::invokeMethod(window, "settingsWindow", Q_RETURN_ARG(QVariant, made)));
        QObject *dialog = made.value<QObject *>();
        QVERIFY(dialog);
        QVERIFY(QMetaObject::invokeMethod(dialog, "openDialog", Q_ARG(QVariant, QStringLiteral("audio")),
                                          Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QVariant())));
        QTRY_VERIFY(dialog->property("outputDevicesLooking").toBool());
        QCOMPARE(dialog->property("outputDevices").toStringList(), QStringList{QStringLiteral("Looking for devices…")});
        QQuickItem *choice = dialog->findChild<QQuickItem *>(QStringLiteral("setting_audio.outputDevice"));
        QVERIFY(choice);
        QVERIFY(!choice->isEnabled());
        QElapsedTimer responsive;
        responsive.start();
        QTest::qWait(300);
        QVERIFY2(responsive.elapsed() < 2000, "the event loop stalled while the listing was stuck");
        QCOMPARE(application->audioRoute(), application::OutputRoute{});

        stuck->release->count_down();
        QTRY_VERIFY(!dialog->property("outputDevicesLooking").toBool());
        QCOMPARE(dialog->property("outputDevices").toStringList(),
                 (QStringList{QStringLiteral("System default"), QStringLiteral("Speakers"), QStringLiteral("Headset")}));
        QVERIFY(choice->isEnabled());
        QCOMPARE(dialog->property("values").toMap().value(QStringLiteral("audio.outputDevice")).toInt(), 0);
        QCOMPARE(application->audioRoute(), (application::OutputRoute{"dev-speakers", "Speakers", true}));

        QVERIFY(QMetaObject::invokeMethod(dialog, "close"));
        QVERIFY(QMetaObject::invokeMethod(dialog, "openDialog", Q_ARG(QVariant, QStringLiteral("audio")),
                                          Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QVariant())));
        QTRY_COMPARE(dialog->property("outputDevices").toStringList(),
                     (QStringList{QStringLiteral("System default"), QStringLiteral("Speakers"), QStringLiteral("Headset")}));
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

    void anIncubatedMainIsShownOnlyOnceComplete()
    {
        prepare();
        QStringList steps;
        incubate({.created =
                      [&](QQuickWindow &created) {
                          steps << QStringLiteral("created");
                          QVERIFY(!created.isVisible());
                      },
                  .complete =
                      [&](QQuickWindow &complete) {
                          steps << QStringLiteral("complete");
                          QVERIFY(!complete.isVisible());
                          QVERIFY(!complete.property("framed").toBool());
                      }});
        QVERIFY(window);
        QCOMPARE(steps, (QStringList{QStringLiteral("created"), QStringLiteral("complete")}));
        QVERIFY(window->isVisible());
        QTRY_VERIFY(window->property("framed").toBool());
    }

    void anIncubatedMainIsBuiltLikeASynchronousOne()
    {
        load();
        QStringList synchronous;
        namesAtFirstFrame(*window, synchronous);
        QTRY_VERIFY_WITH_TIMEOUT(!synchronous.isEmpty(), 20000);
        QVERIFY(synchronous.size() > 500);
        cleanup();

        prepare();
        QStringList incubated;
        QStringList loading;
        incubate({.complete = [&](QQuickWindow &complete) {
            loading = loadersStillLoading(&complete);
            namesAtFirstFrame(complete, incubated);
        }});
        QVERIFY2(loading.isEmpty(), qPrintable(loading.join(QStringLiteral(", "))));
        QTRY_VERIFY_WITH_TIMEOUT(!incubated.isEmpty(), 20000);
        const QStringList missing = only(synchronous, incubated);
        const QStringList extra = only(incubated, synchronous);
        QVERIFY2(missing.isEmpty() && extra.isEmpty(),
                 qPrintable(QStringLiteral("missing: %1; extra: %2")
                                .arg(missing.join(QStringLiteral(", ")), extra.join(QStringLiteral(", ")))));
    }

    void gettingStartedOpensAfterTheFirstFrameOfAnIncubatedMain()
    {
        QTest::failOnWarning(QRegularExpression(QStringLiteral("TypeError")));
        prepare(true);
        QVERIFY(application->gettingStartedDue());
        bool openBeforeTheFrame = false;
        std::unique_ptr<FirstFrame> firstFrame;
        incubate({.complete = [&](QQuickWindow &complete) {
            firstFrame = std::make_unique<FirstFrame>(&complete, [&] { openBeforeTheFrame = gettingStarted() != nullptr; });
        }});
        QVERIFY(firstFrame);
        QTRY_VERIFY(firstFrame->seen);
        QVERIFY2(!openBeforeTheFrame, "the setup opened before the main window's first frame");
        QTRY_VERIFY(gettingStarted());
    }

    void aSavedLayoutLeavesAnIncubatedMainHiddenUntilComplete()
    {
        QTest::failOnWarning(QRegularExpression(QStringLiteral("TypeError")));
        load(true);
        QVERIFY(QTest::qWaitForWindowExposed(window));
        QTRY_VERIFY(window->property("arrangementSettled").toBool());
        QVERIFY(application->workspaceLayout().save());
        const QString layout = dir->filePath(QStringLiteral("layout.json"));
        QTRY_VERIFY(QFileInfo::exists(layout));
        reopen(true);
        QVERIFY(application->gettingStartedDue());

        bool completed = false;
        int shownBeforeComplete = 0;
        incubate({.created =
                      [&](QQuickWindow &created) {
                          QObject::connect(&created, &QWindow::visibleChanged, application.get(), [&](bool shown) {
                              if (shown && !completed)
                                  ++shownBeforeComplete;
                          });
                      },
                  .complete = [&](QQuickWindow &) { completed = true; }});
        if (QTest::currentTestFailed())
            return;
        QCOMPARE(shownBeforeComplete, 0);
        QTRY_VERIFY_WITH_TIMEOUT(gettingStarted(), 10000);
    }

    void aClosedPanelsBodyIsBuiltOnItsFirstOpenAndKept()
    {
        start();
        QTRY_VERIFY(window->property("arrangementSettled").toBool());
        const QJSValue panels = window->property("panels").value<QJSValue>();
        const auto panel = [&](const char *name) -> QObject * {
            for (quint32 i = 0, n = panels.property(QStringLiteral("length")).toUInt(); i < n; ++i)
                if (QObject *found = panels.property(i).toQObject(); found && found->objectName() == QLatin1StringView(name))
                    return found;
            return nullptr;
        };
        const auto body = [&](const char *name) { return panel(name)->property("bodyItem").value<QQuickItem *>(); };
        for (const char *closed : {"historyPanel", "searchPanel", "automationPanel", "spellPanel", "qcNotesPanel", "logPanel",
                                   "nodeGraphPanelHost", "templatePanel", "timingPanel", "postprocessorPanel", "stylesPanel",
                                   "explorerPanel", "referencePanel"})
            QVERIFY2(panel(closed) && !body(closed), closed);
        QVERIFY(!window->findChild<QObject *>(QStringLiteral("historyTool")));

        QVERIFY(QMetaObject::invokeMethod(window, "showPanel", Q_ARG(QVariant, QVariant::fromValue(window->findChild<QObject *>(QStringLiteral("historyDock"))))));
        QTRY_VERIFY(body("historyPanel"));
        QQuickItem *built = body("historyPanel");
        QCOMPARE(built->objectName(), QStringLiteral("historyTool"));
        QVERIFY(QMetaObject::invokeMethod(window->findChild<QObject *>(QStringLiteral("historyDock")), "close"));
        QTRY_VERIFY(!window->findChild<QObject *>(QStringLiteral("historyDock"))->property("isOpen").toBool());
        QCOMPARE(body("historyPanel"), built);

        QQuickItem *log = ui::Docking().ensureBody(QStringLiteral("Log"));
        QVERIFY(log);
        QCOMPARE(body("logPanel"), log);
        QVERIFY(!window->findChild<QObject *>(QStringLiteral("logDock"))->property("isOpen").toBool());
    }

    void aPanelTheDefaultLayoutLeavesOpenIsBuiltBeforeTheArrangementSettles()
    {
        prepare();
        QTemporaryDir project;
        QVERIFY(project.isValid());
        QVERIFY(application->openFolder(project.path(), 0).value(QStringLiteral("ok")).toBool());
        bool arranged = false;
        bool explorerOpen = false;
        bool explorerBuilt = false;
        QObject::connect(
            &application->workspaceLayout(), &ui::WorkspaceLayoutController::arrangedChanged, application.get(),
            [&] {
                arranged = true;
                QObject *root = engine->rootObjects().first();
                auto *dock = root->findChild<QObject *>(QStringLiteral("explorerDock"));
                explorerOpen = dock && dock->property("isOpen").toBool();
                const QJSValue panels = root->property("panels").value<QJSValue>();
                for (quint32 i = 0, n = panels.property(QStringLiteral("length")).toUInt(); i < n; ++i)
                    if (QObject *panel = panels.property(i).toQObject(); panel && panel->objectName() == u"explorerPanel")
                        explorerBuilt = panel->property("bodyItem").value<QQuickItem *>() != nullptr;
            },
            static_cast<Qt::ConnectionType>(Qt::DirectConnection | Qt::SingleShotConnection));
        engine->setInitialProperties(application->qmlProperties());
        engine->loadFromModule("Hikari.Ui", "Main");
        QVERIFY(!engine->rootObjects().isEmpty());
        window = qobject_cast<QQuickWindow *>(engine->rootObjects().first());
        QVERIFY(QTest::qWaitForWindowExposed(window));
        QTRY_VERIFY(arranged);
        QVERIFY(explorerOpen);
        QVERIFY(explorerBuilt);
    }

    void anIncubatedMainRestoresItsSavedLayoutBeforeTheFirstFrame()
    {
        load();
        QVERIFY(QTest::qWaitForWindowExposed(window));
        QTRY_VERIFY(window->property("arrangementSettled").toBool());
        auto *history = window->findChild<QObject *>(QStringLiteral("historyDock"));
        QVERIFY(QMetaObject::invokeMethod(window, "showPanel", Q_ARG(QVariant, QVariant::fromValue(history))));
        QTRY_VERIFY(history->property("isOpen").toBool());
        QVERIFY(application->workspaceLayout().save());
        QTRY_VERIFY(QFileInfo::exists(dir->filePath(QStringLiteral("layout.json"))));
        reopen(false);

        bool firstFrame = false;
        bool arrangedAtTheFirstFrame = false;
        bool historyOpenAtTheFirstFrame = false;
        bool historyBuiltAtTheFirstFrame = false;
        incubate({.complete =
                      [&](QQuickWindow &built) {
                          QObject::connect(
                              &built, &QQuickWindow::afterAnimating, application.get(),
                              [&, window = &built] {
                                  firstFrame = true;
                                  arrangedAtTheFirstFrame = application->workspaceLayout().arranged();
                                  auto *dock = window->findChild<QObject *>(QStringLiteral("historyDock"));
                                  auto *panel = window->findChild<QQuickItem *>(QStringLiteral("historyPanel"));
                                  historyOpenAtTheFirstFrame = dock && dock->property("isOpen").toBool();
                                  historyBuiltAtTheFirstFrame = panel && panel->property("bodyItem").value<QQuickItem *>();
                              },
                              static_cast<Qt::ConnectionType>(Qt::DirectConnection | Qt::SingleShotConnection));
                      }});
        if (QTest::currentTestFailed())
            return;
        QTRY_VERIFY(firstFrame);
        QVERIFY(arrangedAtTheFirstFrame);
        QVERIFY(historyOpenAtTheFirstFrame);
        QVERIFY(historyBuiltAtTheFirstFrame);
    }

    void aFileForwardedWhileMainIncubatesOpensInIt()
    {
        prepare();
        const QString path = writeAss(dir->filePath(QStringLiteral("forwarded.ass")));
        QVERIFY(!path.isEmpty());
        app::ForwardedLaunches forwarded(*application);
        bool takenWhileIncubating = false;
        QStringList titlesAtCompletion;
        incubate({.created =
                      [&](QQuickWindow &created) {
                          takenWhileIncubating = !created.isVisible();
                          forwarded.take({QStringList{path}, QString()});
                      },
                  .complete =
                      [&](QQuickWindow &complete) {
                          titlesAtCompletion = titles();
                          forwarded.setWindow(&complete);
                      }});
        QVERIFY(window);
        QVERIFY(takenWhileIncubating);
        QVERIFY2(!titlesAtCompletion.contains(QStringLiteral("forwarded.ass")), qPrintable(titlesAtCompletion.join(u',')));
        QTRY_VERIFY_WITH_TIMEOUT(titles().contains(QStringLiteral("forwarded.ass")), 10000);
    }

    void aPanelAPluginShowsAtStartOpensInAnIncubatedMain()
    {
        prepare(false, [this](app::Application::Options &options) {
            const auto put = [this](const QString &path, const QByteArray &bytes) {
                QDir().mkpath(QFileInfo(dir->filePath(path)).absolutePath());
                QFile file(dir->filePath(path));
                QVERIFY(file.open(QIODevice::WriteOnly));
                file.write(bytes);
            };
            put(QStringLiteral("plugins/com.example.shows/hikari-plugin.json"), R"({"id": "com.example.shows", "name": "Shows",
                "version": "1.0.0", "api": 1, "main": "main.lua", "authors": ["Ana"],
                "contributes": {"panels": [{"id": "notes", "title": "Notes", "area": "bottom"}]}})");
            put(QStringLiteral("plugins/com.example.shows/main.lua"), "hikari.panels.show('notes')\n");
            put(QStringLiteral("plugins.json"), R"({"format": 1, "plugins": {"com.example.shows": {"version": "1.0.0", "enabled": true}}})");
            options.plugins = {dir->filePath(QStringLiteral("plugins")), dir->filePath(QStringLiteral("plugin-data")),
                               dir->filePath(QStringLiteral("plugin-cache")), dir->filePath(QStringLiteral("plugins.json"))};
            options.pluginHelper = QStringLiteral(HIKARI_PLUGIN_HELPER);
            options.startServicesAfterMainWindow = true;
        });
        incubate({});
        QVERIFY(window);
        const QString dock = QStringLiteral("pluginDock_plugin:com.example.shows/notes");
        QObject *notes = nullptr;
        QTRY_VERIFY_WITH_TIMEOUT((notes = window->findChild<QObject *>(dock)) && notes->property("isOpen").toBool(), 15000);
    }

    void theMcpServerListensOnlyOnceTheIncubatedMainHasLoaded()
    {
        prepare(false, [](app::Application::Options &options) { options.startServicesAfterMainWindow = true; });
        application->settingsStore()->set(app::AiFeatures::kOffSetting, false);
        application->settingsStore()->set(app::AiMcp::kSetting, true);
        auto *mcp = qobject_cast<app::AiMcp *>(application->aiSettings()->mcp());
        QVERIFY(mcp);
        QVERIFY(!mcp->server());
        bool listeningWhileIncubating = true;
        bool listeningOnceLoaded = false;
        incubate({.created = [&](QQuickWindow &) { listeningWhileIncubating = mcp->server() != nullptr; },
                  .complete = [&](QQuickWindow &) { listeningOnceLoaded = mcp->server() != nullptr; }});
        QVERIFY(window);
        QVERIFY(!listeningWhileIncubating);
        QVERIFY(listeningOnceLoaded);
        QVERIFY(!mcp->server()->socketName().isEmpty());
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

    void theLayoutMenusOfAnIncubatedMainListTheLayoutsThenTheActions()
    {
        load();
        QVERIFY(QTest::qWaitForWindowExposed(window));
        QTRY_VERIFY(window->property("arrangementSettled").toBool());
        QVERIFY(application->workspaceLayout().saveLayoutAs(QStringLiteral("Mine")));
        application->workspaceLayout().fileWrites().finishWrites();
        reopen(false);
        incubate({});
        if (QTest::currentTestFailed())
            return;

        const QStringList expected = {QStringLiteral("Editing"),
                                      QStringLiteral("Timing"),
                                      QStringLiteral("Translation"),
                                      QStringLiteral("Typesetting"),
                                      QStringLiteral("Karaoke"),
                                      QStringLiteral("Mine"),
                                      QStringLiteral("-"),
                                      QStringLiteral("Save layout as…"),
                                      QStringLiteral("Reset this layout"),
                                      QStringLiteral("Restore the previous layout"),
                                      QStringLiteral("Manage layouts"),
                                      QStringLiteral("-"),
                                      QStringLiteral("Lock layout")};
        const QString rows = expected.join(QStringLiteral(" | "));
        QCOMPARE(menuRows(window->findChild<QObject *>(QStringLiteral("layoutSwitcherMenu"))).join(QStringLiteral(" | ")), rows);
        QVERIFY(QMetaObject::invokeMethod(window, "buildMenus"));
        QTRY_COMPARE(menuRows(window->findChild<QObject *>(QStringLiteral("viewLayoutMenu"))).join(QStringLiteral(" | ")), rows);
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
