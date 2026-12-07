#include "automation_manager_controller.h"
#include "hikari/application/automation_registry.h"
#include "hikari/backends/automation_manager.h"
#include "menu_rows.h"

#include <QAccessible>
#include <QDir>
#include <QQmlExtensionPlugin>
#include <QQuickItem>
#include <QQuickView>
#include <QtMath>
#include <QtTest>

#include <vector>

Q_IMPORT_QML_PLUGIN(Hikari_UiPlugin)

using hikari::backends::AutomationManager;
using hikari::ui::AutomationManagerController;

namespace {

QObject *findNamed(QQuickItem *root, const QString &name)
{
    if (!root)
        return nullptr;
    if (root->objectName() == name)
        return root;
    for (QQuickItem *child : root->childItems())
        if (QObject *found = findNamed(child, name))
            return found;
    return nullptr;
}

}

class AutomationManagerUiTests : public QObject {
    Q_OBJECT

    std::unique_ptr<AutomationManager> manager;
    std::unique_ptr<AutomationManagerController> controller;
    std::unique_ptr<QQuickView> view;

    QObject *item(const QString &name) { return findNamed(view->rootObject(), name); }
    QString scriptState(int index) { return controller->scripts().value(index).toMap().value("state").toString(); }

private slots:
    void init()
    {
        manager = std::make_unique<AutomationManager>(QStringLiteral(HIKARI_LUA_HELPER), QStringLiteral(HIKARI_LUA_INCLUDE));
        controller = std::make_unique<AutomationManagerController>(*manager);
        view = std::make_unique<QQuickView>();
        view->setInitialProperties({{QStringLiteral("controller"), QVariant::fromValue(controller.get())}});
        view->loadFromModule("Hikari.Ui", "AutomationManager");
        QVERIFY(view->rootObject());
        view->resize(480, 640);
        view->show();
    }
    void cleanup()
    {
        view.reset();
        controller.reset();
        manager.reset();
    }

    void scriptsAndMacrosAppearWithTheirAliases()
    {
        controller->load(QStringLiteral(HIKARI_LUA_FIXTURES "/host-fixture.lua"));
        QTRY_COMPARE(scriptState(0), QStringLiteral("ready"));
        const auto script = controller->scripts().value(0).toMap();
        QCOMPARE(script.value("name").toString(), QStringLiteral("Host fixture"));
        const auto macros = script.value("macros").toList();
        QCOMPARE(macros.value(2).toMap().value("name").toString(), QStringLiteral("Count"));
        QCOMPARE(macros.value(2).toMap().value("alias").toString(), QStringLiteral("host-fixture.lua:2"));
        QTRY_VERIFY(item(QStringLiteral("macro_0_2")));
        QCOMPARE(item(QStringLiteral("macro_0_2"))->property("text").toString(), QStringLiteral("Count"));
        QCOMPARE(item(QStringLiteral("state_0"))->property("scriptState").toString(), QStringLiteral("ready"));
        QVERIFY(!item(QStringLiteral("state_0"))->property("visible").toBool());
    }

    void scriptAndMacroMenusReadInTheirOrder()
    {
        controller->load(QStringLiteral(HIKARI_LUA_FIXTURES "/host-fixture.lua"));
        QTRY_COMPARE(scriptState(0), QStringLiteral("ready"));
        QQuickItem *macro = nullptr;
        QTRY_VERIFY((macro = qobject_cast<QQuickItem *>(item(QStringLiteral("macro_0_2")))) && macro->isVisible());
        const auto rightClick = [&](QQuickItem *on, QPointF at) {
            QTest::mouseClick(view.get(), Qt::RightButton, {}, on->mapToScene(at).toPoint());
        };
        auto *macroMenu = view->rootObject()->findChild<QObject *>(QStringLiteral("automationMacroMenu"));
        rightClick(macro, QPointF(macro->width() / 2, macro->height() / 2));
        QTRY_VERIFY(macroMenu->property("opened").toBool());
        QCOMPARE(menu_rows::shown(macroMenu), (QStringList{QStringLiteral("macroMenuRun"), QStringLiteral("|"),
                                                           QStringLiteral("macroMenuSetShortcut"),
                                                           QStringLiteral("macroMenuClearShortcut")}));
        QVERIFY(QMetaObject::invokeMethod(macroMenu, "close"));
        QTRY_VERIFY(!macroMenu->property("visible").toBool());

        auto *scriptMenu = view->rootObject()->findChild<QObject *>(QStringLiteral("automationScriptMenu"));
        const QStringList scriptRows{QStringLiteral("scriptMenuReload"), QStringLiteral("scriptMenuEdit"), QStringLiteral("|"),
                                     QStringLiteral("scriptMenuUnload")};
        auto *reload = qobject_cast<QQuickItem *>(item(QStringLiteral("reload_0")));
        QVERIFY(reload);
        rightClick(reload, QPointF(-40, reload->height() / 2));
        QTRY_VERIFY(scriptMenu->property("opened").toBool());
        QCOMPARE(menu_rows::shown(scriptMenu), scriptRows);
        QVERIFY(QMetaObject::invokeMethod(scriptMenu, "close"));
        QTRY_VERIFY(!scriptMenu->property("visible").toBool());
        auto *options = qobject_cast<QQuickItem *>(item(QStringLiteral("scriptMenu_0")));
        QVERIFY(options);
        QCOMPARE(options->property("text").toString(), QStringLiteral("More options"));
        QAccessibleInterface *accessible = QAccessible::queryAccessibleInterface(options);
        QVERIFY(accessible);
        const QVariantMap script = controller->scripts().value(0).toMap();
        QCOMPARE(accessible->text(QAccessible::Description),
                 script.value("name").toString().isEmpty() ? script.value("fileName").toString() : script.value("name").toString());
        QTest::mouseClick(view.get(), Qt::LeftButton, {},
                          options->mapToScene(QPointF(options->width() / 2, options->height() / 2)).toPoint());
        QTRY_VERIFY(scriptMenu->property("opened").toBool());
        QCOMPARE(menu_rows::shown(scriptMenu), scriptRows);
        QVERIFY(QMetaObject::invokeMethod(scriptMenu, "close"));
    }

    void theBuiltinTemplaterReloadsButIsNeitherEditedNorUnloaded()
    {
        const QString builtin = QString::fromUtf8(hikari::application::kBuiltinKaraokeTemplater);
        controller->setAutoload([] { return QStringList(); }, [](const QString &, bool) {});
        controller->load(builtin);
        QTRY_COMPARE_WITH_TIMEOUT(scriptState(0), QStringLiteral("ready"), 30'000);
        const auto script = controller->scripts().value(0).toMap();
        QVERIFY(script.value("builtIn").toBool());
        QCOMPARE(script.value("name").toString(), QStringLiteral("Karaoke Templater"));
        QCOMPARE(script.value("fileName").toString(), QStringLiteral("kara-templater.lua"));
        QCOMPARE(script.value("macros").toList().value(1).toMap().value("alias").toString(),
                 QStringLiteral("kara-templater.lua:1"));
        QVERIFY(QTest::qWaitForWindowExposed(view.get()));
        QTRY_VERIFY(item(QStringLiteral("builtIn_0")));
        QVERIFY(item(QStringLiteral("builtIn_0"))->property("visible").toBool());
        QVERIFY(!item(QStringLiteral("enabled_0"))->property("visible").toBool());
        QVERIFY(item(QStringLiteral("reload_0"))->property("visible").toBool());
        auto *options = qobject_cast<QQuickItem *>(item(QStringLiteral("scriptMenu_0")));
        QVERIFY(options);
        QTest::mouseClick(view.get(), Qt::LeftButton, {},
                          options->mapToScene(QPointF(options->width() / 2, options->height() / 2)).toPoint());
        auto *scriptMenu = view->rootObject()->findChild<QObject *>(QStringLiteral("automationScriptMenu"));
        QTRY_VERIFY(scriptMenu->property("opened").toBool());
        const auto row = [&](const char *name) { return scriptMenu->findChild<QObject *>(QLatin1String(name)); };
        QVERIFY(row("scriptMenuReload")->property("enabled").toBool());
        QVERIFY(!row("scriptMenuEdit")->property("enabled").toBool());
        QVERIFY(!row("scriptMenuUnload")->property("enabled").toBool());
        QVERIFY(QMetaObject::invokeMethod(scriptMenu, "close"));
    }

    void aFailedLoadSaysWhy()
    {
        controller->load(QStringLiteral(HIKARI_LUA_FIXTURES "/syntax-error.lua"));
        QTRY_COMPARE(scriptState(0), QStringLiteral("failed"));
        QTRY_VERIFY(item(QStringLiteral("error_0")));
        const QString error = item(QStringLiteral("error_0"))->property("text").toString();
        QVERIFY2(error.startsWith(QStringLiteral("syntax-error.lua:")), qPrintable(error));
        QVERIFY(error.contains(QStringLiteral("expected")));
        QVERIFY(item(QStringLiteral("error_0"))->property("visible").toBool());
    }

    void autoloadScriptsHaveAnEnabledBox()
    {
        const QString on = QStringLiteral(HIKARI_LUA_FIXTURES "/host-fixture.lua");
        const QString off = QStringLiteral("/scripts/off.lua");
        QStringList disabled{off};
        QList<std::pair<QString, bool>> toggled;
        controller->setAutoload([&] { return disabled; },
                                [&](const QString &path, bool enabled) { toggled.append({path, enabled}); });
        controller->load(on);
        QTRY_COMPARE(scriptState(0), QStringLiteral("ready"));
        QCOMPARE(scriptState(1), QStringLiteral("disabled"));
        QVERIFY(QTest::qWaitForWindowExposed(view.get()));
        QTRY_VERIFY(item(QStringLiteral("enabled_1")));
        auto *offBox = qobject_cast<QQuickItem *>(item(QStringLiteral("enabled_1")));
        QVERIFY(offBox->isVisible());
        QVERIFY(!offBox->property("checked").toBool());
        QVERIFY(!item(QStringLiteral("reload_1"))->property("visible").toBool());
        QVERIFY(!item(QStringLiteral("state_1"))->property("visible").toBool());
        QVERIFY(item(QStringLiteral("enabled_0"))->property("checked").toBool());
        if (const QString out = qEnvironmentVariable("HIKARI_AUTOMATION_SHOT_DIR"); !out.isEmpty()) {
            QVERIFY(QDir().mkpath(out));
            QTest::qWait(300);
            QVERIFY(view->grabWindow().save(out + QStringLiteral("/automation-autoload-enabled.png")));
        }
        QVERIFY(QMetaObject::invokeMethod(offBox, "click"));
        QCOMPARE(toggled, (QList<std::pair<QString, bool>>{{off, true}}));
        auto *onBox = qobject_cast<QQuickItem *>(item(QStringLiteral("enabled_0")));
        QTest::mouseClick(view.get(), Qt::LeftButton, {},
                          onBox->mapToScene(QPointF(onBox->width() / 2, onBox->height() / 2)).toPoint());
        QCOMPARE(toggled.last(), std::pair(on, false));
        QVERIFY(controller->reload(on));
        QCOMPARE(scriptState(0), QStringLiteral("loading"));
        QTRY_VERIFY(!item(QStringLiteral("enabled_0"))->property("enabled").toBool());
        QTRY_COMPARE(scriptState(0), QStringLiteral("ready"));
        QTRY_VERIFY(item(QStringLiteral("enabled_0"))->property("enabled").toBool());
    }

    void reloadIsVisible()
    {
        const QString path = QStringLiteral(HIKARI_LUA_FIXTURES "/host-fixture.lua");
        controller->load(path);
        QTRY_COMPARE(scriptState(0), QStringLiteral("ready"));
        QVERIFY(controller->reload(path));
        QCOMPARE(scriptState(0), QStringLiteral("loading"));
        QCOMPARE(controller->scripts().value(0).toMap().value("generation").toULongLong(), 2ull);
        QTRY_COMPARE(scriptState(0), QStringLiteral("ready"));
    }

    void theNarrowestPanelKeepsEveryRowsControlsInside()
    {
        controller->load(QStringLiteral(HIKARI_LUA_FIXTURES "/host-fixture.lua"));
        QTRY_COMPARE(scriptState(0), QStringLiteral("ready"));
        const qreal narrowest = view->rootObject()->property("minimumSize").toSizeF().width();
        QVERIFY(narrowest > 0);
        view->setResizeMode(QQuickView::SizeRootObjectToView);
        view->resize(qCeil(narrowest), 640);
        QTRY_COMPARE(view->rootObject()->width(), qreal(qCeil(narrowest)));
        QQuickItem *macro = nullptr;
        QTRY_VERIFY((macro = qobject_cast<QQuickItem *>(item(QStringLiteral("macro_0_2")))) && macro->isVisible());
        QTest::mouseClick(view.get(), Qt::LeftButton, {}, macro->mapToScene(QPointF(48, macro->height() / 2)).toPoint());

        for (const char *name : {"automationView", "automationRepeat", "automationFilter", "scripts", "reload_0",
                                 "scriptMenu_0", "run_0_2", "keys_0_2"}) {
            QQuickItem *control = nullptr;
            QTRY_VERIFY2((control = qobject_cast<QQuickItem *>(item(QLatin1StringView(name)))) && control->isVisible(),
                         name);
            const qreal right = control->mapToScene(QPointF(control->width(), 0)).x();
            QVERIFY2(right <= view->width() + 0.5, qPrintable(QStringLiteral("%1 ends at %2 in a %3 wide panel")
                                                                  .arg(QLatin1StringView(name))
                                                                  .arg(right)
                                                                  .arg(view->width())));
        }
    }

    void runningOneMacroDisablesTheOthers()
    {
        const QString path = QStringLiteral(HIKARI_LUA_FIXTURES "/host-fixture.lua");
        controller->load(path);
        QTRY_COMPARE(scriptState(0), QStringLiteral("ready"));
        QTRY_VERIFY(item(QStringLiteral("macro_0_4")));
        QVERIFY(QMetaObject::invokeMethod(item(QStringLiteral("run_0_4")), "clicked"));
        QTRY_VERIFY(controller->busy());
        QTRY_VERIFY(!item(QStringLiteral("run_0_2"))->property("enabled").toBool());
        QVERIFY(!controller->run(path, 2));
        controller->cancel();
        QTRY_VERIFY(!controller->busy());
        QTRY_VERIFY(item(QStringLiteral("run_0_2"))->property("enabled").toBool());
    }

    void anExportFilterRunsWhileNoMacroDoes()
    {
        const QString filters = QStringLiteral(HIKARI_LUA_FIXTURES "/export_filters.lua");
        const QString macros = QStringLiteral(HIKARI_LUA_FIXTURES "/host-fixture.lua");
        controller->load(filters);
        controller->load(macros);
        QTRY_COMPARE(scriptState(0), QStringLiteral("ready"));
        QTRY_COMPARE(scriptState(1), QStringLiteral("ready"));
        using Outcome = hikari::backends::LuaScriptHost::RunOutcome;
        std::vector<Outcome> finished;
        QObject receiver;
        connect(manager.get(), &AutomationManager::runFinished, &receiver,
                [&](const QString &, Outcome outcome, const QString &) { finished.push_back(outcome); });
        QVERIFY(manager->runFilter(filters.toStdString(), 1, {}, {}));
        QVERIFY(manager->busy());
        QVERIFY(!manager->run(macros.toStdString(), 2));
        QVERIFY(!manager->runFilter(filters.toStdString(), 0, {}, {}));
        QTRY_COMPARE(finished.size(), 1u);
        QVERIFY(finished.front() == Outcome::Ok);
        QVERIFY(manager->host(filters.toStdString())->lastResult());
        QVERIFY(!manager->runFilter(filters.toStdString(), 99, {}, {}));
    }
};

QTEST_MAIN(AutomationManagerUiTests)
#include "automation_manager_ui_tests.moc"
