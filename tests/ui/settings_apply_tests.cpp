#include "hikari/app/application.h"
#include "settings_store.h"

#include <QTemporaryDir>
#include <QtTest>

#include <memory>

using namespace hikari;

class SettingsApplyTests : public QObject {
    Q_OBJECT

    std::unique_ptr<QTemporaryDir> home;
    std::unique_ptr<app::Application> application;

    ui::SettingsStore &store() const { return *application->settingsStore(); }

private slots:
    void init()
    {
        home = std::make_unique<QTemporaryDir>();
        QVERIFY(home->isValid());
        app::Application::Options o;
        o.settingsFile = home->filePath(QStringLiteral("settings.toml"));
        o.playbackAudio = false;
        o.spellingBackend = {};
        o.legacyAutosaveDir = home->filePath(QStringLiteral("Subs"));
        application = std::make_unique<app::Application>(o);
    }

    void cleanup()
    {
        application.reset();
        home.reset();
    }

    void theWindowsReloadKeepsEveryValueItOpenedWith()
    {
        const QStringList activities{QStringLiteral("typesetting"), QStringLiteral("timing")};
        store().setValue(QStringLiteral("privacy.discordActivities"), activities);
        const QVariantMap opened = application->openSettingsDialog().value(QStringLiteral("values")).toMap();
        const QVariantMap reloaded = application->currentSettings();
        for (auto it = opened.cbegin(); it != opened.cend(); ++it)
            QVERIFY2(reloaded.contains(it.key()), qPrintable(it.key()));
        QCOMPARE(reloaded.value(QStringLiteral("privacy.discordActivities")).toStringList(), activities);
    }

    void theAiSideBarChoiceIsStored()
    {
        application->applySettings({{QStringLiteral("appearance.aiSideBar"), QStringLiteral("end")}});
        QCOMPARE(store().text("appearance.aiSideBar"), QStringLiteral("end"));
        application->applySettings({{QStringLiteral("appearance.aiSideBar"), QStringLiteral("start")}});
        QCOMPARE(store().text("appearance.aiSideBar"), QStringLiteral("start"));
    }

    void anUnknownAiSideBarEdgeIsIgnored()
    {
        application->applySettings({{QStringLiteral("appearance.aiSideBar"), QStringLiteral("end")}});
        application->applySettings({{QStringLiteral("appearance.aiSideBar"), QStringLiteral("middle")}});
        QCOMPARE(store().text("appearance.aiSideBar"), QStringLiteral("end"));
    }
};

QTEST_MAIN(SettingsApplyTests)
#include "settings_apply_tests.moc"
