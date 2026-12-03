#include "hikari/application/automation_registry.h"
#include "hikari/app/application.h"
#include "hikari/application/generated_runs.h"
#include "docking.h"
#include "qtest_parts.h"
#include "shell_controller.h"
#include "template_editor_controller.h"
#include "video_view_controller.h"

#include <QDeadlineTimer>
#include <QDir>
#include <QFile>
#include <QQmlApplicationEngine>
#include <QQuickItem>
#include <QQuickWindow>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QTimer>
#include <QtQml/qqmlextensionplugin.h>
#include <QtTest>

#include <algorithm>
#include <functional>
#include <set>

Q_IMPORT_QML_PLUGIN(Hikari_UiPlugin)

using namespace hikari;

namespace {

QObject *findIn(QQuickItem *at, const QString &name)
{
    if (!at)
        return nullptr;
    if (at->objectName() == name)
        return at;
    if (QObject *o = at->findChild<QObject *>(name, Qt::FindDirectChildrenOnly))
        return o;
    for (QQuickItem *child : at->childItems())
        if (QObject *found = findIn(child, name))
            return found;
    return nullptr;
}

}

class TemplateEditorShellTests : public QObject {
    Q_OBJECT

    QTemporaryDir dir;
    app::Application *application = nullptr;
    QQmlApplicationEngine *engine = nullptr;
    QQuickWindow *window = nullptr;

    QObject *root() const { return engine->rootObjects().first(); }
    QObject *object(const QString &name) const
    {
        if (QObject *o = root()->findChild<QObject *>(name))
            return o;
        for (QWindow *w : QGuiApplication::topLevelWindows())
            if (auto *q = qobject_cast<QQuickWindow *>(w))
                if (QObject *o = findIn(q->contentItem(), name))
                    return o;
        return nullptr;
    }
    QQuickItem *item(const QString &name) const { return qobject_cast<QQuickItem *>(object(name)); }
    QString textOf(const QString &name) const
    {
        const QObject *o = object(name);
        return o ? o->property("text").toString() : QString();
    }
    ui::TemplateEditorController &editor() { return application->templateEditor(); }
    application::EditSession *session()
    {
        const auto target = application->workspace().editingTarget();
        return target ? application->files().session(*target) : nullptr;
    }
    void showPanel(const char *dock)
    {
        QVERIFY(QMetaObject::invokeMethod(root(), "showPanel", Q_ARG(QVariant, QVariant::fromValue(object(QLatin1String(dock))))));
        QTRY_VERIFY(object(QLatin1String(dock))->property("isOpen").toBool());
    }
    void click(QQuickItem *at)
    {
        QVERIFY(at);
        QTest::mouseClick(at->window(), Qt::LeftButton, {},
                          at->mapToScene(QPointF(at->width() / 2, at->height() / 2)).toPoint());
    }

    bool loadTemplater()
    {
        application->automation().load(std::string(hikari::application::kBuiltinKaraokeTemplater));
        QDeadlineTimer deadline(30'000);
        while (!deadline.hasExpired()) {
            const auto scripts = application->automation().scripts();
            if (std::ranges::any_of(scripts, [](const auto &s) { return s.path == std::string(hikari::application::kBuiltinKaraokeTemplater); }) &&
                std::ranges::none_of(scripts, [](const auto &s) {
                    return s.state == application::ScriptStatus::State::Loading;
                }))
                return true;
            QCoreApplication::processEvents(QEventLoop::AllEvents, 50);
        }
        return false;
    }
    bool openSong(const char *name, bool video, bool trust = true)
    {
        const QString path = dir.filePath(QLatin1String(name));
        QFile::remove(path);
        if (!QFile::copy(QStringLiteral(HIKARI_KARAOKE_CORPUS "/") + QLatin1String(name), path))
            return false;
        QFile::setPermissions(path, QFileDevice::ReadOwner | QFileDevice::WriteOwner);
        return openPath(path, video, trust);
    }
    bool openPath(const QString &path, bool video, bool trust = true)
    {
        if (!application->openFile(path) || !loadTemplater())
            return false;
        if (trust)
            editor().trustDocument();
        if (video) {
            application->video().openVideo(QStringLiteral("?dummy:23.976000:1000:1280:720:28:30:64:"));
            if (!QTest::qWaitFor([&] { return application->video().session().shownFrame().value_or(-1) >= 0; }, 20'000))
                return false;
        }
        for (const auto *l : session()->document().lines())
            if (application::isKaraokeLine(*l) && !application::templateKindOf(*l)) {
                application->clickLine(l->id.value, 0);
                return true;
            }
        return false;
    }

    QString writeSong(const QString &name, const QString &events)
    {
        const QString path = dir.filePath(name);
        QFile f(path);
        if (!f.open(QIODevice::WriteOnly | QIODevice::Truncate))
            return {};
        f.write(QStringLiteral(
                    "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n[V4+ Styles]\n"
                    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, "
                    "Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, "
                    "MarginL, MarginR, MarginV, Encoding\n"
                    "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,8,20,20,20,1"
                    "\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n")
                    .toUtf8()
                + events.toUtf8());
        return path;
    }
    void openPanelMenu()
    {
        QObject *menu = object(QStringLiteral("panelOptionsMenu"));
        QVERIFY(QMetaObject::invokeMethod(menu, "openFor", Q_ARG(QVariant, QVariant::fromValue(object(QStringLiteral("templateDock")))),
                                          Q_ARG(QVariant, QVariant::fromValue<QObject *>(item(QStringLiteral("templatePanel"))))));
        QTRY_VERIFY(menu->property("opened").toBool());
    }

    bool writes(const std::function<bool()> &save)
    {
        QSignalSpy written(application, &app::Application::documentWritten);
        QSignalSpy failed(application, &app::Application::documentWriteFailed);
        return save() && QTest::qWaitFor([&] { return !written.isEmpty() || !failed.isEmpty(); }, 10'000) &&
               failed.isEmpty();
    }
    bool fileHas(const char *name, const char *tag) const
    {
        QFile f(dir.filePath(QLatin1String(name)));
        return f.open(QIODevice::ReadOnly) && f.readAll().contains(tag);
    }

private slots:
    void init()
    {
        QVERIFY(dir.isValid());
        app::Application::Options options;
        options.settingsFile = dir.filePath(QStringLiteral("settings.toml"));
        options.playbackAudio = false;
        if (QTest::currentTestFunction() == QByteArrayLiteral("aTemplateTypedBeforeATabChangeIsAutosaved"))
            options.recoveryDir = dir.filePath(QStringLiteral("Recovery"));
        application = new app::Application(options);
        // MUST KILL: spelling off only to keep its missing-dictionary notice off the panel
        application->settingsStore()->setValue(QStringLiteral("editor.spellchecker"), false);
        engine = new QQmlApplicationEngine;
        ui::attachDocking(*engine);
        engine->setInitialProperties(application->qmlProperties());
        engine->loadFromModule("Hikari.Ui", "Main");
        QVERIFY(!engine->rootObjects().isEmpty());
        window = qobject_cast<QQuickWindow *>(root());
        QVERIFY(window);
        window->resize(1280, 800);
        window->requestActivate();
        QVERIFY(QTest::qWaitForWindowExposed(window));
    }
    void cleanup()
    {
        delete engine;
        delete application;
        engine = nullptr;
        application = nullptr;
    }

    void itIsATabBesideTheLineEditorAndPreviewsOnlyWhileShown()
    {
        auto *dock = object(QStringLiteral("templateDock"));
        QVERIFY(dock);
        QVERIFY(!dock->property("isOpen").toBool());
        QCOMPARE(dock->property("title").toString(), QStringLiteral("Template editor"));
        QVERIFY(QMetaObject::invokeMethod(object(QStringLiteral("viewMenu")), "build"));
        QVERIFY(object(QStringLiteral("panelMenuTemplate")));
        QVERIFY(openSong("stock-tutorials.ass", false));
        QVERIFY(!editor().shown());
        showPanel("templateDock");
        QTRY_VERIFY(editor().shown());
        auto *docking = engine->singletonInstance<QObject *>("Hikari.Ui", "Docking");
        QVERIFY(docking);
        int tabs = 0, editorTabs = 0;
        QVERIFY(QMetaObject::invokeMethod(docking, "tabCount", Q_RETURN_ARG(int, tabs), Q_ARG(QString, QStringLiteral("Template"))));
        QVERIFY(QMetaObject::invokeMethod(docking, "tabCount", Q_RETURN_ARG(int, editorTabs), Q_ARG(QString, QStringLiteral("Editor"))));
        QVERIFY(tabs >= 2);
        QCOMPARE(tabs, editorTabs);
        auto *eye = item(QStringLiteral("templatePreviewOnVideo"));
        QVERIFY(eye);
        QTRY_VERIFY(eye->isVisible());
        QCOMPARE(eye->window(), window);
        QTRY_VERIFY2_WITH_TIMEOUT(editor().hasPreview(),
                                  qPrintable(QStringLiteral("available %1 source %2 shown %3 problems %4: %5")
                                                 .arg(editor().available()).arg(editor().source())
                                                 .arg(editor().shown()).arg(editor().hasProblems())
                                                 .arg(editor().problem())),
                                  20'000);
        showPanel("editorDock");
        QTRY_VERIFY(!editor().shown());
        QTRY_VERIFY(!eye->isVisible());
        showPanel("templateDock");
        QTRY_VERIFY(editor().shown());
    }

    void theVideoShowsThePreviewWithABadge()
    {
        QVERIFY(openSong("stock-tutorials.ass", true));
        showPanel("templateDock");
        QTRY_VERIFY_WITH_TIMEOUT(editor().videoPreview(), 20'000);
        auto *badge = item(QStringLiteral("videoTemplateBadge"));
        QVERIFY(badge);
        QTRY_VERIFY(badge->isVisible());
        QCOMPARE(textOf(QStringLiteral("videoTemplateBadgeText")),
                 QStringLiteral("<b>Preview</b> · line %1 · not applied").arg(editor().sourceNumber()));
        QVERIFY(application->videoView().toggleRenderCost());
        auto *cost = item(QStringLiteral("videoRenderCost"));
        QTRY_VERIFY(cost->isVisible());
        QVERIFY(cost->property("textTop").toReal() >= badge->height() + 8);
        click(item(QStringLiteral("templatePreviewOnVideo")));
        QTRY_VERIFY(!editor().previewOnVideo());
        QTRY_VERIFY(!badge->isVisible());
        QCOMPARE(cost->property("textTop").toReal(), 8.0);
        QVERIFY(application->videoView().toggleRenderCost());
    }

    void applyIsTheShellsRunAndOneUndoStep()
    {
        QVERIFY(openSong("stock-tutorials.ass", false));
        showPanel("templateDock");
        const std::size_t lines = session()->document().lines().size();
        auto *apply = item(QStringLiteral("templateApply"));
        QTRY_VERIFY_WITH_TIMEOUT(apply->isEnabled(), 20'000);
        QSignalSpy done(&application->automation(), &app::AutomationShell::runCompleted);
        click(apply);
        QVERIFY(done.wait(30'000));
        QVERIFY(done.first().at(0).toBool());
        QVERIFY(session()->document().lines().size() > lines);
        QTRY_VERIFY(textOf(QStringLiteral("templateStatus")).startsWith(QStringLiteral("Applied: ")));
        QVERIFY(session()->undo());
        QCOMPARE(session()->document().lines().size(), lines);
    }

    void aTemplateTypedBeforeATabChangeIsKept()
    {
        QVERIFY(openSong("km-minimal.ass", false));
        QVERIFY(openSong("stock-tutorials.ass", false));
        application->selectTab(1);
        showPanel("templateDock");
        QTRY_VERIFY_WITH_TIMEOUT(!editor().text().isEmpty(), 20'000);
        application::EditSession *typed = session();
        const core::LineId id{editor().current()};
        const auto textOfTyped = [&] {
            for (const auto *l : typed->document().lines())
                if (l->id == id)
                    return std::u8string(l->text);
            return std::u8string();
        };
        editor().setText(editor().text() + QStringLiteral("{\\bord7}"));
        application->selectTab(0);
        QVERIFY(std::u8string_view(textOfTyped()).ends_with(u8"{\\bord7}"));
        QVERIFY(typed->isDirty());
        QVERIFY(!session()->isDirty());
        QTRY_VERIFY_WITH_TIMEOUT(!editor().text().isEmpty(), 20'000);
        editor().setText(editor().text() + QStringLiteral("{\\bord8}"));
        QCOMPARE(application->reviewCloseTab(0).size(), qsizetype(1));
    }

    void aTemplateTypedBeforeATabChangeIsAutosaved()
    {
        QVERIFY(openSong("km-minimal.ass", false));
        QVERIFY(openSong("stock-tutorials.ass", false));
        application->selectTab(1);
        showPanel("templateDock");
        QTRY_VERIFY_WITH_TIMEOUT(!editor().text().isEmpty(), 20'000);
        const auto typed = *application->workspace().editingTarget();
        QVERIFY(!application->autosavePending(typed));
        editor().setText(editor().text() + QStringLiteral("{\\bord7}"));
        application->selectTab(0);
        QVERIFY(application->autosavePending(typed));
    }

    void thePreviewFollowsTheLineEditorsMoves()
    {
        QVERIFY(openSong("stock-tutorials.ass", false));
        showPanel("templateDock");
        const auto first = session()->selection().active;
        QVERIFY(first);
        QTRY_COMPARE_WITH_TIMEOUT(editor().source(), first->value, 20'000);
        std::optional<core::LineId> reached;
        for (int k = 0; k < 20 && !reached; ++k) {
            QVERIFY(application->editor().nextLine(1));
            const auto active = session()->selection().active;
            for (const auto *l : session()->document().lines())
                if (active && l->id == *active && application::isKaraokeLine(*l) &&
                    !application::templateKindOf(*l) && *active != *first)
                    reached = active;
        }
        QVERIFY(reached);
        QCOMPARE(editor().source(), reached->value);
    }

    void aShortcutsRunSeesTheEditJustTyped()
    {
        QVERIFY(openSong("stock-tutorials.ass", false));
        showPanel("templateDock");
        QTRY_VERIFY_WITH_TIMEOUT(item(QStringLiteral("templateApply"))->isEnabled(), 20'000);
        editor().setText(editor().text() + QStringLiteral("{\\bord7}"));
        QSignalSpy done(&application->automation(), &app::AutomationShell::runCompleted);
        QVERIFY(application->automation().run(std::string(hikari::application::kBuiltinKaraokeTemplater), 0, app::AutomationShell::RunOrigin::Hotkey));
        QVERIFY(done.wait(30'000));
        QVERIFY(done.first().at(0).toBool());
        QVERIFY(std::ranges::any_of(session()->document().lines(), [](const core::LineRecord *l) {
            return application::isGeneratedLine(*l) && std::u8string_view(l->text).find(u8"bord7") != std::u8string_view::npos;
        }));
    }

    void undoTakesBackTheTemplateJustTyped()
    {
        QVERIFY(openSong("stock-tutorials.ass", false));
        showPanel("templateDock");
        QTRY_VERIFY_WITH_TIMEOUT(!editor().text().isEmpty(), 20'000);
        editor().setDelays(150, 60'000);
        const core::LineId id{editor().current()};
        const auto stored = [&] {
            for (const auto *l : session()->document().lines())
                if (l->id == id)
                    return std::u8string(l->text);
            return std::u8string();
        };
        const std::u8string before = stored();
        const QString shown = editor().text();
        editor().setText(shown + QStringLiteral("{\\bord7}"));
        QVERIFY(application->editor().undo());
        QVERIFY(stored() == before);
        QVERIFY(session()->canRedo());
        QTRY_COMPARE(editor().text(), shown);
        QVERIFY(application->editor().redo());
        QVERIFY(std::u8string_view(stored()).ends_with(u8"{\\bord7}"));
        QVERIFY(application->editor().undo());
        QVERIFY(stored() == before);
        QTest::qWait(300);
        QCOMPARE(editor().text(), shown);
        QVERIFY(session()->canRedo());
    }

    void aSaveWritesTheTemplateJustTyped()
    {
        QVERIFY(openSong("stock-tutorials.ass", false));
        showPanel("templateDock");
        editor().setDelays(150, 60'000);
        QVERIFY(!session()->isDirty());
        editor().setText(editor().text() + QStringLiteral("{\\bord8}"));
        QVERIFY(writes([&] { return application->saveAll().isEmpty(); }));
        QVERIFY(fileHas("stock-tutorials.ass", "bord8"));
        QVERIFY(!session()->isDirty());
        editor().setText(editor().text() + QStringLiteral("{\\bord9}"));
        QVERIFY(writes([&] { return application->editor().save(); }));
        QVERIFY(fileHas("stock-tutorials.ass", "bord9"));
        QVERIFY(!session()->isDirty());
    }

    void aSaveLandsWhileAnotherProgramBrieflyReadsTheFile()
    {
        QVERIFY(openSong("stock-tutorials.ass", false));
        showPanel("templateDock");
        editor().setText(editor().text() + QStringLiteral("{\\bord9}"));
        QFile reader(dir.filePath(QStringLiteral("stock-tutorials.ass")));
        QVERIFY(reader.open(QIODevice::ReadOnly));
        QTimer::singleShot(300, &reader, &QFile::close);
        QVERIFY(writes([&] { return application->editor().save(); }));
        QVERIFY(fileHas("stock-tutorials.ass", "bord9"));
    }

    void aFileRunsNoCodeUntilTheUserPreviewsIt()
    {
        showPanel("templateDock");
        QVERIFY(openSong("stock-tutorials.ass", false, false));
        QTest::qWait(500);
        QVERIFY(!editor().trusted());
        QVERIFY(!editor().hasPreview());
        editor().trustDocument();
        QTRY_VERIFY_WITH_TIMEOUT(editor().hasPreview(), 20'000);
        QVERIFY(openSong("km-minimal.ass", false, false));
        application->selectTab(1);
        QTRY_VERIFY(!editor().trusted());
        application->selectTab(0);
        QTRY_VERIFY(editor().trusted());
    }

    void thePreviewFollowsTheLineClicked()
    {
        QVERIFY(openSong("stock-tutorials.ass", true));
        showPanel("templateDock");
        QTRY_VERIFY_WITH_TIMEOUT(editor().source() != 0, 20'000);
        const auto first = editor().source();
        // MUST KILL: a throwaway first playback with a fixed 500 ms wait opens the player
        application->video().loopRange(editor().sourceStartMs(), editor().sourceEndMs());
        QTest::qWait(500);
        application->video().pause();
        application->video().loopRange(editor().sourceStartMs(), editor().sourceEndMs());
        QTRY_VERIFY(application->video().playing());
        for (const auto *l : session()->document().lines())
            if (application::isKaraokeLine(*l) && !application::templateKindOf(*l) && l->id.value != first) {
                application->clickLine(l->id.value, 0);
                QTRY_COMPARE(editor().source(), l->id.value);
                return;
            }
        QFAIL("no second karaoke Line");
    }

    void theLoopFollowsTheLinePreviewed()
    {
        QVERIFY(openSong("stock-tutorials.ass", true));
        showPanel("templateDock");
        QTRY_VERIFY_WITH_TIMEOUT(editor().source() != 0, 20'000);
        auto *loop = item(QStringLiteral("templateLoop"));
        QTRY_VERIFY(loop->isEnabled());
        // MUST KILL: a throwaway first playback with a fixed 500 ms wait opens the player
        application->video().loopRange(editor().sourceStartMs(), editor().sourceEndMs());
        QTest::qWait(500);
        application->video().pause();
        click(loop);
        QTRY_VERIFY(application->video().looping());
        const auto first = editor().source();
        QCOMPARE(application->video().session().loopSpan(),
                 std::pair(editor().sourceStartMs(), editor().sourceEndMs()));
        for (const auto *l : session()->document().lines())
            if (application::isKaraokeLine(*l) && !application::templateKindOf(*l) && l->id.value != first) {
                application->clickLine(l->id.value, 0);
                break;
            }
        QTRY_VERIFY(editor().source() != first);
        QTRY_COMPARE(application->video().session().loopSpan(),
                     std::pair(editor().sourceStartMs(), editor().sourceEndMs()));
        QVERIFY(application->video().looping());
        click(loop);
        QTRY_VERIFY(!application->video().looping());
        click(loop);
        QTRY_VERIFY(application->video().looping());
        QVERIFY(application->video().session().seekToMs(static_cast<int>(editor().sourceEndMs()) + 500));
        QTRY_VERIFY(!loop->property("checked").toBool());
        QTest::qWait(300);
        QVERIFY(application->video().playing());
    }

    void aReloadedFileAsksAgain()
    {
        showPanel("templateDock");
        QVERIFY(openSong("stock-tutorials.ass", false));
        QVERIFY(editor().trusted());
        QTRY_VERIFY_WITH_TIMEOUT(editor().hasPreview(), 20'000);
        QVERIFY(application->reloadTarget());
        QTRY_VERIFY(!editor().trusted());
        QTest::qWait(300);
        QVERIFY(!editor().hasPreview());
    }

    void anApplyAcrossAReloadIsRefused()
    {
        QVERIFY(openSong("stock-tutorials.ass", false, false));
        showPanel("templateDock");
        const std::size_t lines = session()->document().lines().size();
        auto *apply = item(QStringLiteral("templateApply"));
        QTRY_VERIFY_WITH_TIMEOUT(apply->isEnabled(), 20'000);
        QSignalSpy done(&application->automation(), &app::AutomationShell::runCompleted);
        click(apply);
        QVERIFY(application->automation().running());
        QVERIFY(application->reloadTarget());
        QVERIFY(done.wait(30'000));
        QVERIFY(!done.first().at(0).toBool());
        QCOMPARE(session()->document().lines().size(), lines);
        QVERIFY(!editor().trusted());
        QVERIFY(editor().lastApply().isEmpty());
    }

    void applyOnAnotherTabLeavesThisTabsSummary()
    {
        QVERIFY(openSong("km-minimal.ass", false));
        QVERIFY(openSong("stock-tutorials.ass", false));
        QCOMPARE(application->tabs().size(), qsizetype(2));
        application->selectTab(1);
        QCOMPARE(application->currentTab(), 1);
        showPanel("templateDock");
        auto *apply = item(QStringLiteral("templateApply"));
        QTRY_VERIFY_WITH_TIMEOUT(apply->isEnabled(), 20'000);
        QSignalSpy done(&application->automation(), &app::AutomationShell::runCompleted);
        click(apply);
        QVERIFY(application->automation().running());
        application->selectTab(0);
        QVERIFY(done.wait(30'000));
        QVERIFY(done.first().at(0).toBool());
        QVERIFY(editor().lastApply().isEmpty());
        QTest::qWait(100);
        QVERIFY(!textOf(QStringLiteral("templateStatus")).startsWith(QStringLiteral("Applied: ")));
        application->selectTab(1);
        QTRY_VERIFY(!editor().lastApply().isEmpty());
        QCOMPARE(editor().changedCount(), 0);
        QVERIFY(editor().trusted());
    }

    void anApplyWithAProblemNamesItAndShowsTheLine()
    {
        const QString path = writeSong(
            QStringLiteral("colr.ass"),
            QStringLiteral("Comment: 0,0:00:00.00,0:00:00.00,Default,helpers,0,0,0,code line,"
                           "if line.text_stripped == \"hika\" then colr(1) end\n"
                           "Comment: 0,0:00:00.00,0:00:00.00,Default,fade in,0,0,0,template syl,{\\fad(150,0)}\n"
                           "Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,karaoke,{\\k50}ki{\\k50}ra\n"
                           "Dialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,karaoke,{\\k50}hi{\\k50}ka\n"));
        QVERIFY(openPath(path, false));
        showPanel("templateDock");
        QTRY_COMPARE(textOf(QStringLiteral("templateRowNote_0")), QStringLiteral("Default · helpers"));
        QCOMPARE(textOf(QStringLiteral("templateRowNote_1")), QStringLiteral("Default · fade in"));
        auto *apply = item(QStringLiteral("templateApply"));
        QTRY_VERIFY_WITH_TIMEOUT(apply->isEnabled(), 20'000);
        const std::uint64_t code = session()->document().lines().front()->id.value;
        QSignalSpy done(&application->automation(), &app::AutomationShell::runCompleted);
        click(apply);
        QVERIFY(done.wait(30'000));
        QTRY_VERIFY(item(QStringLiteral("templateOutcome"))->isVisible());
        const QString said = textOf(QStringLiteral("templateOutcomeText"));
        QVERIFY2(said.startsWith(QStringLiteral("Templates applied with problems: code line, line 1: ")), qPrintable(said));
        QVERIFY2(said.contains(QStringLiteral("colr")) && said.endsWith(QLatin1Char('.')) && !said.endsWith(QStringLiteral("..")),
                 qPrintable(said));
        QVERIFY(!item(QStringLiteral("templateStatus"))->isVisible());
        QCOMPARE(editor().current(), code);
        QTRY_VERIFY(item(QStringLiteral("templateFailingLine"))->isVisible());
        QVERIFY(item(QStringLiteral("templateFailingLine"))->height() > 0);
        click(item(QStringLiteral("templateShowLine")));
        QTRY_COMPARE(application->shell().activeLineNumber(), 1);
        click(item(QStringLiteral("templateDetails")));
        QTRY_VERIFY(object(QStringLiteral("automationDock"))->property("isOpen").toBool());
        QVERIFY(application->editor().undo());
        QTRY_VERIFY(!item(QStringLiteral("templateOutcome"))->isVisible());
        QVERIFY(!item(QStringLiteral("templateFailingLine"))->isVisible());
    }

    void applyingSaysHowFarItIsAndStops()
    {
        QString events = QStringLiteral("Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,code line,"
                                        "local s = 0 for i = 1, 4e6 do s = s + math.sin(i) end\n"
                                        "Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\fad(150,0)}\n");
        for (int i = 0; i < 40; ++i)
            events += QStringLiteral("Dialogue: 0,0:00:%1.00,0:00:%1.50,Default,,0,0,0,karaoke,{\\k25}ki{\\k25}ra\n")
                          .arg(i + 10);
        QVERIFY(openPath(writeSong(QStringLiteral("slow.ass"), events), false));
        showPanel("templateDock");
        auto *apply = item(QStringLiteral("templateApply"));
        QTRY_VERIFY_WITH_TIMEOUT(apply->isEnabled(), 20'000);
        const std::size_t lines = session()->document().lines().size();
        QSignalSpy done(&application->automation(), &app::AutomationShell::runCompleted);
        click(apply);
        QTRY_VERIFY(item(QStringLiteral("templateApplying"))->isVisible());
        QVERIFY(editor().applying());
        QTRY_VERIFY(textOf(QStringLiteral("templateApplyingText")).startsWith(QStringLiteral("Applying templates")));
        QVERIFY(item(QStringLiteral("templateApplyingTrack"))->isVisible());
        QVERIFY(!item(QStringLiteral("templateStatus"))->isVisible());
        click(item(QStringLiteral("templateApplyingStop")));
        QVERIFY(done.wait(30'000));
        QTRY_VERIFY(!item(QStringLiteral("templateApplying"))->isVisible());
        QVERIFY(!editor().applying());
        QCOMPARE(application->automation().lastOutcome(), QStringLiteral("cancelled"));
        QCOMPARE(session()->document().lines().size(), lines);
        QVERIFY(!item(QStringLiteral("templateOutcome"))->isVisible());
    }

    void aFileWithoutTemplatesOffersANewOneAndThePresets()
    {
        QVERIFY(openPath(writeSong(QStringLiteral("plain.ass"),
                                   QStringLiteral("Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\k50}ki{\\k50}ra\n")),
                         false));
        showPanel("templateDock");
        QTRY_VERIFY(item(QStringLiteral("templateEmpty"))->isVisible());
        QVERIFY(!item(QStringLiteral("templateBody"))->isVisible());
        QCOMPARE(textOf(QStringLiteral("templateEmptyTitle")), QStringLiteral("No templates in this file"));
        click(item(QStringLiteral("templateFromPreset")));
        QObject *picker = object(QStringLiteral("templatePresetPicker"));
        QTRY_VERIFY(picker->property("opened").toBool());
        QTRY_VERIFY(object(QStringLiteral("templatePresetPick_0")));
        QVERIFY(QMetaObject::invokeMethod(picker, "close"));
        QTRY_VERIFY(!picker->property("visible").toBool());
        click(item(QStringLiteral("templateNewTemplate")));
        QTRY_VERIFY(object(QStringLiteral("templateNewMenu"))->property("opened").toBool());
        QVERIFY(QMetaObject::invokeMethod(object(QStringLiteral("templateNew_0")), "triggered"));
        QTRY_COMPARE(editor().templateCount(), 1);
        QTRY_VERIFY(item(QStringLiteral("templateBody"))->isVisible());
        QVERIFY(!item(QStringLiteral("templateEmpty"))->isVisible());
    }

    void thePanelMenuAppliesToTheSelectedLinesAndSetsTheLanguage()
    {
        QVERIFY(openSong("stock-tutorials.ass", false));
        showPanel("templateDock");
        QTRY_VERIFY_WITH_TIMEOUT(editor().canApplySelected(), 20'000);
        openPanelMenu();
        QObject *selected = nullptr;
        QTRY_VERIFY((selected = object(QStringLiteral("panelOptions_templateApplySelected"))));
        QCOMPARE(selected->property("text").toString(), QStringLiteral("Apply to the selected lines"));
        QVERIFY(selected->property("enabled").toBool());
        QSignalSpy done(&application->automation(), &app::AutomationShell::runCompleted);
        QVERIFY(QMetaObject::invokeMethod(selected, "triggered"));
        QVERIFY(done.wait(30'000));
        QVERIFY(done.first().at(0).toBool());
        QVERIFY(!editor().karaOKMode());
        openPanelMenu();
        QObject *language = nullptr;
        QTRY_VERIFY((language = object(QStringLiteral("panelOptions_templateMode"))));
        QCOMPARE(language->property("title").toString(), QStringLiteral("Template language"));
        QTRY_VERIFY(object(QStringLiteral("panelOptions_templateMode_1")));
        QVERIFY(object(QStringLiteral("panelOptions_templateMode_1"))->property("checked").toBool());
        QVERIFY(QMetaObject::invokeMethod(object(QStringLiteral("panelOptions_templateMode_0")), "triggered"));
        QTRY_VERIFY(editor().karaOKMode());
    }

    void screenshots()
    {
        const QString out = qEnvironmentVariable("HIKARI_TEMPLATE_SHOT_DIR");
        if (out.isEmpty())
            QSKIP("HIKARI_TEMPLATE_SHOT_DIR is not set");
        QVERIFY(QDir().mkpath(out));
        window->resize(1600, 1000);
        const QString path = dir.filePath(QStringLiteral("song.ass"));
        QFile f(path);
        QVERIFY(f.open(QIODevice::WriteOnly | QIODevice::Truncate));
        f.write("[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\nWrapStyle: 0\n\n"
                "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, "
                "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, "
                "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
                "Style: T1a,Noto Sans,72,&H00FFFFFF,&H00B469FF,&H00301018,&H80000000,-1,0,0,0,100,100,0,0,1,3,0,8,10,10,"
                "40,1\n"
                "Style: T2a,Noto Sans,44,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,"
                "70,1\n\n"
                "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                "Comment: 0,0:00:00.00,0:00:00.00,T1a,,0,0,0,code once,function fade_in(t) return t * 2 end\n"
                "Comment: 0,0:00:00.00,0:00:00.00,T1a,,0,0,0,template pre-line,"
                "{\\an8\\pos($center,$top)\\fad(300,200)\\1a&H80&}\n"
                "Comment: 1,0:00:00.00,0:00:00.00,T1a,,0,0,0,template syl noblank,"
                "!retime(\"syl\",-200,0)!{\\an5\\pos($scenter,$smiddle)\\fad(150,0)\\t(200,!200+$sdur!,"
                "\\fscx125\\fscy125\\1c&HB469FF&)\\t(!200+$sdur!,!400+$sdur!,\\fscx100\\fscy100)}\n"
                "Comment: 0,0:00:00.00,0:00:00.00,T2a,,0,0,0,template line keeptags,{\\an2\\fad(200,200)}\n"
                "Dialogue: 0,0:00:01.00,0:00:04.50,T1a,,0,0,0,,{\\k32}ki {\\k28}mi {\\k41}no {\\k25}na {\\k60}mae\n"
                "Dialogue: 0,0:00:04.60,0:00:08.00,T1a,,0,0,0,,{\\k30}ha{\\k30}ru {\\k40}no {\\k30}ka{\\k40}ze\n"
                "Dialogue: 0,0:00:01.00,0:00:08.00,T2a,,0,0,0,,{\\k60}Your {\\k60}name, {\\k60}carried {\\k40}on "
                "{\\k40}the {\\k60}spring {\\k80}wind\n");
        f.close();
        QVERIFY(openPath(path, true, false));
        QVERIFY(QMetaObject::invokeMethod(object(QStringLiteral("audioDock")), "close"));
        showPanel("templateDock");
        auto &settings = *application->settingsStore();
        settings.setValue(QStringLiteral("appearance.followSystem"), false);
        const auto shoot = [&](const QString &name) {
            for (const char *code : {"light", "dark", "highContrastWhite", "highContrastBlack"}) {
                settings.setValue(QStringLiteral("appearance.theme"), QString::fromLatin1(code));
                QTest::qWait(400);
                QImage shot;
                QTRY_VERIFY((shot = window->grabWindow(), !shot.isNull() && shot.width() > 0));
                QVERIFY(shot.save(out + QStringLiteral("/template-") + name + QLatin1Char('-') + QLatin1String(code) +
                                  QStringLiteral(".png")));
            }
        };
        QTRY_VERIFY(item(QStringLiteral("templateTrustBar"))->isVisible());
        QTest::qWait(500);
        shoot(QStringLiteral("trust"));
        editor().trustDocument();
        QTRY_VERIFY_WITH_TIMEOUT(editor().videoPreview(), 20'000);
        application->video().showFrameAt(qRound(2.0 * 23.976));
        QTest::qWait(1500);
        for (const char *code : {"light", "dark"}) {
            settings.setValue(QStringLiteral("appearance.theme"), QString::fromLatin1(code));
            QTest::qWait(400);
            QQuickItem *video = item(QStringLiteral("videoPanel"));
            QVERIFY(video);
            const qreal dpr = window->effectiveDevicePixelRatio();
            const QRectF r = video->mapRectToScene(QRectF(0, 0, video->width(), video->height()));
            QVERIFY(window->grabWindow().copy(QRectF(r.topLeft() * dpr, r.size() * dpr).toRect())
                        .save(out + QStringLiteral("/template-video-") + QLatin1String(code) + QStringLiteral(".png")));
        }
        for (const QVariant &v : editor().templates())
            if (v.toMap().value(QStringLiteral("effect")).toString().startsWith(QStringLiteral("template syl"))) {
                editor().setCurrent(v.toMap().value(QStringLiteral("id")).toULongLong());
                break;
            }
        application->video().showFrameAt(qRound(1.75 * 23.976));
        QTest::qWait(1500);
        shoot(QStringLiteral("editor"));
        const QString text = editor().text();
        editor().setText(QStringLiteral("{\\fscx!math.rnd(1,5)!}") + text);
        QTRY_VERIFY_WITH_TIMEOUT(editor().hasProblems(), 20'000);
        QTest::qWait(500);
        shoot(QStringLiteral("problem"));
        editor().setText(text);
        QTRY_VERIFY_WITH_TIMEOUT(!editor().hasProblems(), 20'000);
        auto *field = item(QStringLiteral("templateText"));
        field->forceActiveFocus();
        field->setProperty("cursorPosition", 0);
        for (const char c : QByteArray("{\\pos($s"))
            QTest::keyClick(window, c);
        auto *list = object(QStringLiteral("templateCompletion"));
        QTRY_VERIFY(list->property("opened").toBool());
        QTRY_VERIFY_WITH_TIMEOUT(!editor().values().isEmpty(), 20'000);
        QTest::qWait(300);
        shoot(QStringLiteral("variables"));
        QTest::keyClick(window, Qt::Key_Escape);
        QTRY_VERIFY(!list->property("opened").toBool());
        editor().setText(text);
        editor().commit();
        auto *dock = object(QStringLiteral("templateDock"));
        dock->setProperty("isFloating", true);
        auto *panel = item(QStringLiteral("templatePanel"));
        QTRY_VERIFY(panel && panel->window() != window);
        QQuickWindow *floating = panel->window();
        floating->resize(400, 760);
        QTest::qWait(500);
        for (const char *code : {"light", "dark", "highContrastWhite", "highContrastBlack"}) {
            settings.setValue(QStringLiteral("appearance.theme"), QString::fromLatin1(code));
            QTest::qWait(400);
            QImage shot;
            QTRY_VERIFY((shot = floating->grabWindow(), !shot.isNull() && shot.width() > 0));
            QVERIFY(shot.save(out + QStringLiteral("/template-narrow-") + QLatin1String(code) + QStringLiteral(".png")));
        }
        dock->setProperty("isFloating", false);
    }

    QString applyBlocker()
    {
        QStringList rows;
        for (const QVariant &v : editor().templates())
            if (v.toMap().value(QStringLiteral("problem")).toBool()) {
                editor().setCurrent(v.toMap().value(QStringLiteral("id")).toULongLong());
                rows << v.toMap().value(QStringLiteral("effect")).toString() + QStringLiteral(" = ") + editor().problem();
            }
        return QStringLiteral("problem: %1; pending: %2; rows with a problem: %3")
            .arg(editor().problem())
            .arg(editor().previewPending())
            .arg(rows.join(QStringLiteral(", ")));
    }

    void karaokeLayoutScreenshots()
    {
        const QString out = qEnvironmentVariable("HIKARI_SURFACE_SHOT_DIR");
        if (out.isEmpty())
            QSKIP("HIKARI_SURFACE_SHOT_DIR is not set");
        QVERIFY(QDir().mkpath(out));
        auto &settings = *application->settingsStore();
        settings.setValue(QStringLiteral("appearance.followSystem"), false);
        QString events = QStringLiteral(
            "Comment: 0,0:00:00.00,0:00:00.00,Default,helpers,0,0,0,code once,function shade(i) return i * 12 end\n"
            "Comment: 0,0:00:00.00,0:00:00.00,Default,fade in,0,0,0,template syl,"
            "{\\fad(150,0)\\t($start,$mid,\\fscx115)}\n"
            "Comment: 0,0:00:00.00,0:00:00.00,Default,glow,0,0,0,template syl noblank,{\\blur3\\3c&HFFFFFF&}\n"
            "Comment: 0,0:00:00.00,0:00:00.00,Default,top,0,0,0,template line,{\\an8\\fad(200,200)}\n");
        const auto at = [](int seconds) {
            return QStringLiteral("0:%1:%2.00").arg(seconds / 60, 2, 10, QLatin1Char('0')).arg(seconds % 60, 2, 10, QLatin1Char('0'));
        };
        for (int i = 0; i < 24; ++i)
            events += QStringLiteral("Dialogue: 0,%1,%2,Default,,0,0,0,karaoke,"
                                     "{\\k30}We {\\k25}take {\\k30}care {\\k20}of {\\k35}the {\\k40}an{\\k30}i{\\k50}mals\n")
                          .arg(at(10 + i * 4), at(13 + i * 4));
        QVERIFY(openPath(writeSong(QStringLiteral("sprite.ass"), events), true));
        QVERIFY(QMetaObject::invokeMethod(root(), "applyPreset", Q_ARG(QVariant, QStringLiteral("Karaoke"))));
        showPanel("templateDock");
        QTRY_VERIFY2_WITH_TIMEOUT(editor().canApply(), qPrintable(applyBlocker()), 20'000);
        for (const QVariant &v : editor().templates())
            if (v.toMap().value(QStringLiteral("effect")).toString() == QStringLiteral("template syl"))
                editor().setCurrent(v.toMap().value(QStringLiteral("id")).toULongLong());
        const QList<QSize> sizes{{1366, 768}, {1280, 800}};
        const auto shoot = [&](const QString &name) {
            for (const QSize size : sizes) {
                window->resize(size);
                for (const char *code : {"light", "dark", "highContrastWhite", "highContrastBlack"}) {
                    settings.setValue(QStringLiteral("appearance.theme"), QString::fromLatin1(code));
                    QTest::qWait(400);
                    QImage shot;
                    QTRY_VERIFY((shot = window->grabWindow(), !shot.isNull() && shot.width() == size.width()));
                    QVERIFY(shot.save(QStringLiteral("%1/karaoke-%2-%3x%4-%5.png")
                                          .arg(out, name)
                                          .arg(size.width())
                                          .arg(size.height())
                                          .arg(QLatin1String(code))));
                }
            }
        };
        QTest::mouseMove(window, QPoint(1, 1));
        QTest::qWait(800);
        shoot(QStringLiteral("editor"));
        const QString text = editor().text();
        editor().setText(QStringLiteral("{\\fscx!colr(1)!}") + text);
        QTRY_VERIFY_WITH_TIMEOUT(editor().hasProblems(), 20'000);
        shoot(QStringLiteral("preview-problem"));
        editor().setText(text);
        editor().commit();
        QTRY_VERIFY_WITH_TIMEOUT(!editor().hasProblems(), 20'000);
        if (object(QStringLiteral("templateOutcome"))) {
            const auto withCode = [&](const QString &code) {
                for (const QVariant &v : editor().templates())
                    if (v.toMap().value(QStringLiteral("kind")).toString() == QLatin1String("code"))
                        editor().setCurrent(v.toMap().value(QStringLiteral("id")).toULongLong());
                editor().setEffect(QStringLiteral("code line"));
                editor().setText(code);
                editor().commit();
                QTRY_VERIFY2_WITH_TIMEOUT(editor().canApply(), qPrintable(applyBlocker()), 20'000);
            };
            withCode(QStringLiteral("function shade(i) return colr(i * 12) end if line.start_time >= 90000 then shade(1) end"));
            QSignalSpy done(&application->automation(), &app::AutomationShell::runCompleted);
            QVERIFY(editor().apply(false));
            QVERIFY(done.wait(60'000));
            QTRY_VERIFY2(item(QStringLiteral("templateOutcome"))->isVisible(),
                         qPrintable(QStringLiteral("run %1; problems %2")
                                        .arg(application->automation().lastOutcome())
                                        .arg(editor().lastApply().value(QStringLiteral("problems")).toInt())));
            QTest::qWait(800);
            shoot(QStringLiteral("error"));
            withCode(QStringLiteral("local s = 0 for i = 1, 6e7 do s = s + math.sin(i) end"));
            done.clear();
            QVERIFY(editor().apply(false));
            QTRY_VERIFY(item(QStringLiteral("templateApplying"))->isVisible());
            QTRY_VERIFY(application->automation().progressKnown());
            shoot(QStringLiteral("applying"));
            application->automation().cancelRun();
            QVERIFY(!done.isEmpty() || done.wait(60'000));
        }
        QVERIFY(openPath(writeSong(QStringLiteral("plain.ass"),
                                   QStringLiteral("Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\k50}ki{\\k50}ra\n")),
                         true));
        application->selectTab(1);
        application->automation().dismissCard();
        QTRY_VERIFY(item(QStringLiteral("templateEmpty"))->isVisible());
        QTest::qWait(800);
        shoot(QStringLiteral("empty"));
    }

    void aPresetsLinesFoldInTheKaraokeGrid()
    {
        const QString path = dir.filePath(QStringLiteral("fold.ass"));
        QFile f(path);
        QVERIFY(f.open(QIODevice::WriteOnly | QIODevice::Truncate));
        f.write("[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\nWrapStyle: 0\n\n"
                "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, "
                "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, "
                "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
                "Style: Romaji,Noto Sans,64,&H00FFFFFF,&H00FF8C3C,&H00301018,&H80000000,-1,0,0,0,100,100,0,0,1,3,0,8,10,"
                "10,60,1\n\n"
                "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                "Dialogue: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,,{\\k50}ki{\\k50}ra{\\k100}ri\n"
                "Dialogue: 0,0:00:04.00,0:00:06.00,Romaji,,0,0,0,,{\\k100}yo{\\k100}ru\n");
        f.close();
        QVERIFY(openPath(path, false));
        QVERIFY(QMetaObject::invokeMethod(root(), "applyPreset", Q_ARG(QVariant, QStringLiteral("Karaoke"))));
        auto &shell = application->shell();
        QVERIFY(shell.foldGenerated());
        QVERIFY(editor().insertPreset(0));
        QSignalSpy done(&application->automation(), &app::AutomationShell::runCompleted);
        QTRY_VERIFY2_WITH_TIMEOUT(editor().canApply(), qPrintable(applyBlocker()), 20'000);
        QVERIFY(editor().apply(false));
        QVERIFY(done.wait(30'000));
        QVERIFY(done.first().at(0).toBool());
        std::set<core::LineId> generated;
        for (const auto *l : session()->document().lines())
            if (application::isFoldableGeneratedLine(*l))
                generated.insert(l->id);
        QVERIFY(generated.size() > 1);
        std::size_t rows = 0;
        for (const auto id : shell.displayedLines()) {
            if (!generated.contains(id))
                continue;
            QCOMPARE(shell.runFirst(id), std::optional(id));
            QVERIFY(shell.runFolded(id));
            ++rows;
        }
        QVERIFY(rows > 0 && rows < generated.size());
    }

    void presetScreenshots()
    {
        const QString out = qEnvironmentVariable("HIKARI_TEMPLATE_SHOT_DIR");
        if (out.isEmpty())
            QSKIP("HIKARI_TEMPLATE_SHOT_DIR is not set");
        QVERIFY(QDir().mkpath(out));
        window->resize(1600, 1000);
        const QString path = dir.filePath(QStringLiteral("presets.ass"));
        QFile f(path);
        QVERIFY(f.open(QIODevice::WriteOnly | QIODevice::Truncate));
        f.write("[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\nWrapStyle: 0\n\n"
                "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, "
                "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, "
                "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
                "Style: Romaji,Noto Sans,64,&H00FFFFFF,&H00FF8C3C,&H00301018,&H80000000,-1,0,0,0,100,100,0,0,1,3,0,8,10,"
                "10,60,1\n\n"
                "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                "Dialogue: 0,0:00:01.00,0:00:04.50,Romaji,,0,0,0,,{\\k40}ki{\\k35}ra{\\k0} {\\k45}ki{\\k30}ra "
                "{\\k60}hi{\\k50}ka{\\k40}ru\n"
                "Dialogue: 0,0:00:05.00,0:00:07.50,Romaji,,0,0,0,,{\\k50}yo{\\k25}ru{\\k25}no {\\k80}so{\\k70}ra\n");
        f.close();
        QVERIFY(openPath(path, true));
        QVERIFY(QMetaObject::invokeMethod(object(QStringLiteral("audioDock")), "close"));
        showPanel("templateDock");
        auto &settings = *application->settingsStore();
        settings.setValue(QStringLiteral("appearance.followSystem"), false);
        const auto shoot = [&](const QString &name) {
            for (const char *code : {"light", "dark", "highContrastWhite", "highContrastBlack"}) {
                settings.setValue(QStringLiteral("appearance.theme"), QString::fromLatin1(code));
                QTest::qWait(400);
                QImage shot;
                QTRY_VERIFY((shot = window->grabWindow(), !shot.isNull() && shot.width() > 0));
                QVERIFY(shot.save(out + QStringLiteral("/template-") + name + QLatin1Char('-') + QLatin1String(code) +
                                  QStringLiteral(".png")));
            }
        };
        auto *menu = object(QStringLiteral("templateNewMenu"));
        QVERIFY(QMetaObject::invokeMethod(item(QStringLiteral("templateNew")), "clicked"));
        QTRY_VERIFY(menu->property("opened").toBool());
        auto *presets = object(QStringLiteral("templatePresetMenu"));
        QVERIFY(QMetaObject::invokeMethod(presets, "open"));
        QTRY_VERIFY(presets->property("opened").toBool());
        auto *sparkles = item(QStringLiteral("templatePreset_6"));
        QVERIFY(sparkles);
        QTRY_VERIFY(sparkles->isVisible() && sparkles->width() > 0);
        QTest::qWait(500);
        shoot(QStringLiteral("presets-menu"));
        QVERIFY(QMetaObject::invokeMethod(sparkles, "triggered"));
        QTRY_VERIFY(!menu->property("opened").toBool() || QMetaObject::invokeMethod(menu, "close"));
        QTRY_VERIFY_WITH_TIMEOUT(editor().videoPreview(), 20'000);
        application->video().showFrameAt(qRound(2.0 * 23.976));
        QTest::qWait(1500);
        shoot(QStringLiteral("presets-preview"));
        QVERIFY(session()->undo());
        QVERIFY(editor().insertPreset(8));
        QTRY_VERIFY_WITH_TIMEOUT(editor().videoPreview() && !editor().previewPending(), 20'000);
        application->video().showFrameAt(qRound(0.5 * 23.976));
        QTest::qWait(1500);
        shoot(QStringLiteral("presets-preview-letters"));
    }
};

HIKARI_QTEST_MAIN_IN_PARTS(TemplateEditorShellTests)
#include "template_editor_shell_tests.moc"
