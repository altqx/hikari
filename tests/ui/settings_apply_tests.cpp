#include "hikari/app/application.h"
#include "line_table_model.h"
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

    void theGridFilterFollowsAWriteFromOutsideIt()
    {
        auto &filter = application->gridFilter();
        QSignalSpy changed(&filter, &ui::GridFilterController::changed);
        store().set("grid.filterInverted", true);
        store().set("grid.addToFilter", true);
        store().set("grid.filterAfterLoad", true);
        store().set("grid.ignoreFiltering", true);
        store().set("grid.filterStyles", QStringList{QStringLiteral("Sign")});
        store().set("grid.filterBy", 1);
        QVERIFY(filter.inverted());
        QVERIFY(filter.addToFilter());
        QVERIFY(filter.afterLoad());
        QVERIFY(filter.ignoreInActions());
        QCOMPARE(filter.styles(), QStringList{QStringLiteral("Sign")});
        QCOMPARE(filter.filterBy(), 1);
        QCOMPARE(changed.count(), 6);
    }

    void theGridFilterFollowsARowReset()
    {
        auto &filter = application->gridFilter();
        filter.setInverted(true);
        filter.setIgnoreInActions(true);
        store().reset(QStringLiteral("grid.filterInverted"));
        store().reset(QStringLiteral("grid.ignoreFiltering"));
        QVERIFY(!filter.inverted());
        QVERIFY(!filter.ignoreInActions());
    }

    void theGridFilterKeepsItsOwnWriteOfTwoSettings()
    {
        auto &filter = application->gridFilter();
        filter.setStyle(QStringLiteral("Sign"), true);
        QCOMPARE(filter.styles(), QStringList{QStringLiteral("Sign")});
        QCOMPARE(filter.filterBy(), 1);
        QCOMPARE(store().list("grid.filterStyles"), QStringList{QStringLiteral("Sign")});
        QCOMPARE(store().integer("grid.filterBy"), 1);
    }

    void theTagButtonsFollowAWriteFromOutsideThem()
    {
        auto &buttons = application->tagButtons();
        QSignalSpy changed(&buttons, &ui::TagButtonsController::changed);
        store().set("editor.tagButton1", ui::TagButtonsController::toLegacy({QStringLiteral("\\i1"), 0, QStringLiteral("Italic"), {}}));
        store().set("editor.tagButtons", 1);
        QCOMPARE(buttons.count(), 1);
        QCOMPARE(buttons.button(0).name, QStringLiteral("Italic"));
        QCOMPARE(buttons.button(0).tag, QStringLiteral("\\i1"));
        QCOMPARE(changed.count(), 2);
    }

    void theTagButtonsFollowARowReset()
    {
        auto &buttons = application->tagButtons();
        QVERIFY(buttons.add(QStringLiteral("Bold"), QStringLiteral("\\b1"), 0));
        store().reset(QStringLiteral("editor.tagButton1"));
        QCOMPARE(buttons.button(0).name, QStringLiteral("T1"));
        store().reset(QStringLiteral("editor.tagButtons"));
        QCOMPARE(buttons.count(), 0);
    }

    void theTagButtonsKeepTheirOwnWriteOfSeveralSettings()
    {
        auto &buttons = application->tagButtons();
        const QVariantList three{
            QVariantMap{{QStringLiteral("name"), QStringLiteral("Bold")}, {QStringLiteral("tag"), QStringLiteral("\\b1")}},
            QVariantMap{{QStringLiteral("name"), QStringLiteral("Italic")}, {QStringLiteral("tag"), QStringLiteral("\\i1")}},
            QVariantMap{{QStringLiteral("name"), QStringLiteral("Blur")}, {QStringLiteral("tag"), QStringLiteral("\\blur2")}}};
        buttons.replace(three);
        QCOMPARE(buttons.count(), 3);
        QCOMPARE(buttons.button(1).name, QStringLiteral("Italic"));
        QCOMPARE(buttons.button(2).name, QStringLiteral("Blur"));
        QCOMPARE(store().integer("editor.tagButtons"), 3);
        QVERIFY(buttons.move(0, 2));
        QCOMPARE(buttons.button(0).name, QStringLiteral("Blur"));
        QCOMPARE(buttons.button(2).name, QStringLiteral("Bold"));
        buttons.remove(0);
        QCOMPARE(buttons.count(), 2);
        QCOMPARE(buttons.button(0).name, QStringLiteral("Italic"));
        QCOMPARE(buttons.button(1).name, QStringLiteral("Bold"));
    }

    void resetAllResetsTheGridFilterAndTagButtonsShown()
    {
        application->gridFilter().setIgnoreInActions(true);
        application->gridFilter().setInverted(true);
        QVERIFY(application->tagButtons().add(QStringLiteral("Bold"), QStringLiteral("\\b1"), 0));
        application->applySettings({}, true);
        QVERIFY(!application->gridFilter().ignoreInActions());
        QVERIFY(!application->gridFilter().inverted());
        QCOMPARE(application->tagButtons().count(), 0);
    }

    void resetAllResetsTheLineEditorViewAndHiddenColumnsShown()
    {
        auto &editor = application->editor();
        editor.setShowTags(false);
        editor.setShowAsItWas(true);
        editor.setShowFrames(true);
        application->shell().toggleColumn(1);
        QVERIFY(store().boolean("editor.hideTags"));
        QCOMPARE(store().integer("grid.hideColumns"), 1);
        application->applySettings({}, true);
        QVERIFY(editor.showTags());
        QVERIFY(!editor.showAsItWas());
        QVERIFY(!editor.showFrames());
        QCOMPARE(application->shell().hiddenColumns(), 0);
        for (const char *id : {"editor.hideTags", "editor.showAsItWas", "editor.timesToFramesSwitch", "grid.hideColumns"})
            QVERIFY2(!store().contains(id), id);
    }

    void theTabNameLengthFollowsAWriteFromOutsideTheDialog()
    {
        QFile file(home->filePath(QStringLiteral("a-subtitle-file-with-a-rather-long-name-for-its-tab.ass")));
        QVERIFY(file.open(QIODevice::WriteOnly));
        file.write("[Script Info]\nScriptType: v4.00+\n");
        file.close();
        QVERIFY(application->openFile(file.fileName()));
        const auto label = [this] { return application->windowTabs(0).first().toMap().value(QStringLiteral("label")).toString(); };
        QCOMPARE(label().size(), 40);
        QSignalSpy tabs(application.get(), &app::Application::tabsChanged);
        store().setValue(QStringLiteral("program.tabTextMaxChars"), 25);
        QCOMPARE(label().size(), 25);
        QVERIFY(!tabs.isEmpty());
    }

    void showTheOriginalAppliesToOpenTranslatorModeFilesAtOnce()
    {
        const auto write = [this](const char *name, const char *scriptInfo) {
            QFile file(home->filePath(QLatin1String(name)));
            if (!file.open(QIODevice::WriteOnly))
                return QString();
            file.write(QByteArray("[Script Info]\nScriptType: v4.00+\nTLMode: Yes\n") + scriptInfo +
                       "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                       "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{Hola}Hello\n");
            return file.fileName();
        };
        QVERIFY(application->openFile(write("plain.ass", "")));
        QVERIFY(application->openReference(write("forced.ass", "TLMode Showtl: Yes\n")));
        const auto originalShown = [](QAbstractItemModel *lines) {
            return lines->headerData(ui::LineTableModel::TextColumn, Qt::Horizontal).toString() == QStringLiteral("Original text");
        };
        auto &shell = application->shell();
        QVERIFY(!originalShown(shell.lines()));
        QVERIFY(originalShown(shell.referenceLines()));
        store().setValue(QStringLiteral("translation.showOriginal"), true);
        QVERIFY(originalShown(shell.lines()));
        QVERIFY(originalShown(shell.referenceLines()));
        store().setValue(QStringLiteral("translation.showOriginal"), false);
        QVERIFY(!originalShown(shell.lines()));
        QVERIFY(originalShown(shell.referenceLines()));
    }
};

QTEST_MAIN(SettingsApplyTests)
#include "settings_apply_tests.moc"
