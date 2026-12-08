#include "hikari/app/application.h"
#include "settings_store.h"

#include <QDir>
#include <QFile>
#include <QTemporaryDir>
#include <QtTest>

#include <memory>

using namespace hikari;

class SettingsApplyTests : public QObject {
    Q_OBJECT

    std::unique_ptr<QTemporaryDir> home;
    std::unique_ptr<app::Application> application;

    ui::SettingsStore &store() const { return *application->settingsStore(); }

    void start(bool spelling = false)
    {
        app::Application::Options o;
        o.settingsFile = home->filePath(QStringLiteral("settings.toml"));
        o.playbackAudio = false;
        if (!spelling)
            o.spellingBackend = {};
        o.legacyAutosaveDir = home->filePath(QStringLiteral("Subs"));
        application = std::make_unique<app::Application>(o);
    }

private slots:
    void init()
    {
        home = std::make_unique<QTemporaryDir>();
        QVERIFY(home->isValid());
        start();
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

    void checkSpellingFollowsARowResetResetAllAndAnOutsideWrite()
    {
        const QString file = home->filePath(QStringLiteral("brace.ass"));
        QFile ass(file);
        QVERIFY(ass.open(QIODevice::WriteOnly));
        ass.write("[Script Info]\nScriptType: v4.00+\n\n[Events]\n"
                  "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                  "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hi {there\n");
        ass.close();
        QVERIFY(application->openFile(file));
        QTRY_VERIFY(!application->editorSpellingMarks(0).isEmpty());
        application->setSpellingOn(false);
        QVERIFY(application->editorSpellingMarks(0).isEmpty());
        store().reset(QStringLiteral("editor.spellchecker"));
        QVERIFY(!application->editorSpellingMarks(0).isEmpty());
        store().set("editor.spellchecker", false);
        QVERIFY(application->editorSpellingMarks(0).isEmpty());
        application->applySettings({}, true);
        QVERIFY(!application->editorSpellingMarks(0).isEmpty());
    }

    void spellingSideEffectsFollowEveryWritePath()
    {
        QSignalSpy spelling(application.get(), &app::Application::spellingChanged);
        QSignalSpy restarted(application.get(), &app::Application::spellCheckerRestarted);
        store().set("editor.suggestionsOnDoubleClick", true);
        QCOMPARE(spelling.count(), 1);
        store().reset(QStringLiteral("editor.suggestionsOnDoubleClick"));
        QCOMPARE(spelling.count(), 2);
        store().set("editor.dictionaryLanguage", QStringLiteral("pl_PL"));
        QCOMPARE(restarted.count(), 1);
        QVERIFY(spelling.count() > 2);
        store().reset(QStringLiteral("editor.dictionaryLanguage"));
        QCOMPARE(restarted.count(), 2);
    }

    void choosingTheSameDictionaryAgainRestartsSpelling()
    {
        QSignalSpy restarted(application.get(), &app::Application::spellCheckerRestarted);
        QSignalSpy spelling(application.get(), &app::Application::spellingChanged);
        application->setDictionaryLanguage(store().text("editor.dictionaryLanguage"));
        QCOMPARE(restarted.count(), 1);
        QCOMPARE(spelling.count(), 1);
    }

    void checkSpellingTurnedOnRightAfterAFailedStartStaysOn()
    {
        application.reset();
        start(true);
        QCoreApplication::processEvents();
        application->openSpellChecker({}, application->lastUsedWindow());
        application->setSpellingOn(true);
        QSignalSpy spelling(application.get(), &app::Application::spellingChanged);
        QTRY_VERIFY(!spelling.isEmpty());
        QVERIFY(application->spellingOn());
    }

    void aFontChangeRebuildsOpenDialogsOnEveryWritePath()
    {
        QSignalSpy destroyed(application.get(), &app::Application::selectLinesDestroyed);
        application->openSelectLines();
        store().set("program.fontSize", 14);
        QCOMPARE(destroyed.count(), 1);
        application->openSelectLines();
        store().reset(QStringLiteral("program.fontSize"));
        QCOMPARE(destroyed.count(), 2);
        application->openSelectLines();
        application->applySettings({{QStringLiteral("program.font"), QStringLiteral("Noto Serif")},
                                    {QStringLiteral("program.fontSize"), 15}});
        QCOMPARE(store().integer("program.fontSize"), 15);
        QCOMPARE(destroyed.count(), 3);
    }

    void recentTimecodesAreKeptForTheNextStart()
    {
        const QString timecodes = home->filePath(QStringLiteral("times.txt"));
        QFile file(timecodes);
        QVERIFY(file.open(QIODevice::WriteOnly));
        file.write("# timecode format v2\n0\n100\n200\n");
        file.close();
        QCOMPARE(application->openTimecodesFile(timecodes), QString());
        QVERIFY(store().sync());
        application.reset();
        start();
        const QVariantList recent = application->recentTimecodes();
        QCOMPARE(recent.size(), 1);
        QCOMPARE(recent.front().toMap().value(QStringLiteral("path")).toString(), QDir::toNativeSeparators(timecodes));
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
