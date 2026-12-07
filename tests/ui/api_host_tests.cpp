#include "hikari/app/application.h"
#include "hikari/application/hotkeys.h"

#include "docking.h"
#include "line_table_model.h"
#include "settings_store.h"
#include "shell_controller.h"
#include "theme.h"

#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QQmlApplicationEngine>
#include <QQmlExpression>
#include <QQuickWindow>
#include <QtQuickTest/quicktest.h>
#include <QTemporaryDir>
#include <QtTest>

#include <algorithm>
#include <functional>
#include <memory>

using namespace hikari;

namespace {

api::Caller assistant()
{
    return api::Caller{"test.ai", "Test AI", true};
}

api::Caller reviewedAi()
{
    return api::Caller{.id = "ai", .label = "AI", .reviewed = true};
}

}

class ApiHostTest : public QObject {
    Q_OBJECT
    QTemporaryDir root;
    std::unique_ptr<app::Application> application;
    std::unique_ptr<QQmlApplicationEngine> engine;
    std::vector<std::string> heard;

    QQuickWindow *window() const { return qobject_cast<QQuickWindow *>(engine->rootObjects().first()); }
    api::Api &hikariApi() const { return application->apiHost()->api(); }
    application::EditSession &session() const
    {
        return *application->files().session(*application->workspace().editingTarget());
    }
    api::Result call(std::string_view operation, const char *params, const api::Caller &caller = assistant())
    {
        std::optional<api::Result> answer;
        hikariApi().call(caller, operation, *api::Json::parse(params), [&](api::Result r) { answer = std::move(r); });
        if (!answer)
            return api::fail("test_no_reply", std::string(operation));
        return *answer;
    }
    QVariant shell(const QString &code)
    {
        QQmlExpression expression(qmlContext(window()), window(), code);
        const QVariant out = expression.evaluate();
        if (expression.hasError())
            qWarning() << expression.error();
        return out;
    }
    bool aiWrites(core::LineId line, const char *text)
    {
        const auto edit = call("document.apply",
                               QStringLiteral(R"({"revision": %1, "name": "Tightened", "edits": [
            {"op": "set_line", "line": %2, "fields": {"text": "%3"}}]})")
                                   .arg(session().revision())
                                   .arg(line.value)
                                   .arg(QString::fromUtf8(text))
                                   .toUtf8()
                                   .constData(),
                               reviewedAi());
        if (!edit)
            qWarning() << edit.error().message.c_str();
        return bool(edit);
    }
    bool select(core::LineId line)
    {
        return bool(call("selection.set", QStringLiteral(R"({"selected": [%1]})")
                                              .arg(line.value)
                                              .toUtf8()
                                              .constData()));
    }
    int reviewRoleAt(int row) const
    {
        QAbstractItemModel *lines = application->shell().lines();
        return lines->index(row, 0).data(ui::LineTableModel::ReviewRole).toInt();
    }
    std::u8string textAt(std::size_t row) const { return session().document().lines()[row]->text; }
    bool reviewMenuShown()
    {
        return shell(QStringLiteral("(() => { editMenu.build(); for (let i = 0; i < editMenu.count; ++i) { const it = editMenu.itemAt(i);"
                                    " if (it && it.subMenu && it.subMenu.objectName === 'reviewMenu') return true }"
                                    " return false })()"))
            .toBool();
    }
    void shoot(const QString &name)
    {
        const QString out = qEnvironmentVariable("HIKARI_SURFACE_SHOT_DIR");
        if (out.isEmpty())
            return;
        QVERIFY(QDir().mkpath(out));
        shell(QStringLiteral("notices.visible = false"));
        auto restore = qScopeGuard([this] {
            ui::theme::endPreview();
            shell(QStringLiteral("notices.visible = true"));
        });
        for (const auto code : ui::theme::kCodes) {
            ui::theme::preview({{QStringLiteral("appearance.theme"), ui::theme::codeName(code)},
                                {QStringLiteral("appearance.followSystem"), false}});
            QQuickTest::qWaitForPolish(window());
            QTest::qWait(200);
            QVERIFY(window()->grabWindow().save(out + QLatin1Char('/') + name + QLatin1Char('-') +
                                                ui::theme::codeName(code) + QStringLiteral(".png")));
        }
    }
    bool heardEvent(const std::string &name) const { return std::ranges::find(heard, name) != heard.end(); }
    QList<QQuickItem *> visibleNamed(const QString &name) const
    {
        QList<QQuickItem *> out;
        std::function<void(QQuickItem *)> walk = [&](QQuickItem *at) {
            if (!at->isVisible())
                return;
            if (at->objectName() == name)
                out << at;
            for (QQuickItem *child : at->childItems())
                walk(child);
        };
        walk(window()->contentItem());
        return out;
    }
    QQuickItem *changeRowUndo() const
    {
        const auto inItemRow = [](QQuickItem *at) {
            for (; at; at = at->parentItem())
                if (at->objectName() == QLatin1String("reviewItem"))
                    return true;
            return false;
        };
        for (QQuickItem *button : visibleNamed(QStringLiteral("reviewUndo")))
            if (!inItemRow(button))
                return button;
        return nullptr;
    }
    bool clickVisible(const QString &name) const
    {
        const auto found = visibleNamed(name);
        return found.size() == 1 && QMetaObject::invokeMethod(found.front(), "click");
    }

    api::Caller projectAi()
    {
        QDir().mkpath(root.filePath(QStringLiteral("show")));
        api::Caller caller = reviewedAi();
        caller.project = root.filePath(QStringLiteral("show")).toStdString();
        return caller;
    }
    QString projectFile(const QString &name) const { return root.filePath(QStringLiteral("show/") + name); }
    static QByteArray readFile(const QString &path)
    {
        QFile file(path);
        return file.open(QIODevice::ReadOnly) ? file.readAll() : QByteArray();
    }
    static void writeFile(const QString &path, const QByteArray &bytes)
    {
        QDir().mkpath(QFileInfo(path).absolutePath());
        QFile file(path);
        QVERIFY(file.open(QIODevice::WriteOnly | QIODevice::Truncate));
        file.write(bytes);
    }
    QVariantList fileRows() const
    {
        QVariantList out;
        for (const QVariant &turn : application->review()->turns())
            out << turn.toMap().value(QStringLiteral("files")).toList();
        return out;
    }

private slots:
    void init()
    {
        app::Application::Options options;
        options.settingsFile = root.filePath(QStringLiteral("settings.toml"));
        options.playbackAudio = false;
        {
            ui::SettingsStore seed(options.settingsFile);
            seed.set(app::AiFeatures::kOffSetting, false);
            seed.sync();
        }
        application = std::make_unique<app::Application>(options);
        engine = std::make_unique<QQmlApplicationEngine>();
        QVERIFY(ui::attachDocking(*engine));
        engine->setInitialProperties(application->qmlProperties());
        engine->loadFromModule("Hikari.Ui", "Main");
        QVERIFY(!engine->rootObjects().isEmpty());
        QVERIFY(QTest::qWaitForWindowExposed(window()));
        QTRY_VERIFY(window()->property("arrangementSettled").toBool());

        const QString path = root.filePath(QStringLiteral("episode.ass"));
        QFile file(path);
        QVERIFY(file.open(QIODevice::WriteOnly | QIODevice::Truncate));
        file.write("[Script Info]\nScriptType: v4.00+\n\n[Events]\n"
                   "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                   "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,first\n"
                   "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,second\n");
        file.close();
        QVERIFY(application->openFile(path));

        heard.clear();
        QVERIFY(hikariApi().subscribe(assistant(),
                                      {"document.changed", "selection.changed", "command.ran", "panel.changed"},
                                      [this](const api::Event &event) { heard.push_back(event.name); }));
    }
    void cleanup()
    {
        engine.reset();
        application.reset();
    }

    void aWriteIsOneNamedUndoStepAndTheShellUndoesIt()
    {
        const auto first = session().document().lines().front()->id;
        const auto revision = session().revision();
        const std::size_t steps = session().historySize();
        const auto edit = call("document.apply", QStringLiteral(R"({"revision": %1, "name": "Rename", "edits": [
            {"op": "set_line", "line": %2, "fields": {"text": "changed"}}]})")
                                                     .arg(revision)
                                                     .arg(first.value)
                                                     .toUtf8()
                                                     .constData());
        QVERIFY2(edit, edit ? "" : edit.error().message.c_str());
        QCOMPARE(session().historySize(), steps + 1);
        QCOMPARE(session().history().back().name, std::string("Test AI: Rename"));
        QVERIFY(heardEvent("document.changed"));

        const auto undo = call("commands.list", R"({"query": "GLOBAL_UNDO"})");
        QVERIFY(undo);
        const api::Json &command = undo->find("commands")->asArray().at(0);
        QCOMPARE(*command.find("enabled"), api::Json(true));
        QCOMPARE(command.find("keys")->asArray().at(0).asString(), std::string("Ctrl-Z"));

        heard.clear();
        QVERIFY(call("commands.run", R"({"command": "GLOBAL_UNDO"})"));
        QCOMPARE(session().document().lines().front()->text, std::u8string(u8"first"));
        QVERIFY(heardEvent("command.ran"));
        QVERIFY(heardEvent("document.changed"));
    }

    void anAiWriteWaitsInTheGridAndTheLineEditorUntilKept()
    {
        const auto first = session().document().lines().front()->id;
        QVERIFY(aiWrites(first, "changed"));
        QCOMPARE(application->review()->waiting(), 1);
        QCOMPARE(reviewRoleAt(0), int(ui::LineTableModel::ReviewState::Waiting));
        QCOMPARE(reviewRoleAt(1), int(ui::LineTableModel::ReviewState::None));
        QVERIFY(application->review()->isAiStep(int(session().historySize()) - 1));

        QVERIFY(select(first));
        QCOMPARE(application->editor().text(), QStringLiteral("changed"));
        QTRY_VERIFY(shell(QStringLiteral("reviewStrip.visible")).toBool());
        const QVariantMap current = application->review()->current();
        QCOMPARE(current.value(QStringLiteral("caller")).toString(), QStringLiteral("AI"));
        QCOMPARE(current.value(QStringLiteral("name")).toString(), QStringLiteral("Tightened"));
        QCOMPARE(current.value(QStringLiteral("count")).toInt(), 1);
        QVERIFY(current.value(QStringLiteral("before")).toString().contains(QStringLiteral("<s ")));
        QCOMPARE(shell(QStringLiteral("statusStrip.reviewText")).toString(), QStringLiteral("1 AI change(s) to review"));
        QVERIFY(shell(QStringLiteral("root.showPanel(reviewDock), reviewDock.isOpen")).toBool());
        QTRY_VERIFY(shell(QStringLiteral("reviewPanel.bodyItem !== null && reviewPanel.bodyItem.here.length === 1")).toBool());
        shoot(QStringLiteral("ai2-review"));

        const std::size_t steps = session().historySize();
        QVERIFY(shell(QStringLiteral("keepAiChangeAction.trigger(), true")).toBool());
        QCOMPARE(application->review()->waiting(), 0);
        QCOMPARE(session().historySize(), steps);
        QCOMPARE(reviewRoleAt(0), int(ui::LineTableModel::ReviewState::None));
        QTRY_VERIFY(!shell(QStringLiteral("reviewStrip.visible")).toBool());
        QCOMPARE(textAt(0), std::u8string(u8"changed"));
    }

    void undoPutsTheLineBackAsOneStepAndAnEditSinceAsksFirst()
    {
        const auto first = session().document().lines().front()->id;
        QVERIFY(aiWrites(first, "changed"));
        QVERIFY(select(first));
        QVERIFY(application->review()->undoLine(false));
        QCOMPARE(textAt(0), std::u8string(u8"first"));
        QCOMPARE(application->editor().text(), QStringLiteral("first"));
        QCOMPARE(session().history().back().name, std::string("Undo AI change to Line 1"));
        QCOMPARE(application->review()->waiting(), 0);

        QVERIFY(aiWrites(first, "again"));
        const auto revision = session().revision();
        QVERIFY(call("document.apply", QStringLiteral(R"({"revision": %1, "name": "Mine", "edits": [
            {"op": "set_line", "line": %2, "fields": {"text": "mine"}}]})")
                                           .arg(revision)
                                           .arg(first.value)
                                           .toUtf8()
                                           .constData()));
        QCOMPARE(reviewRoleAt(0), int(ui::LineTableModel::ReviewState::EditedSince));
        QCOMPARE(application->review()->lineEditedSince(), 1);
        QVERIFY(shell(QStringLiteral("undoAiChangeAction.trigger(), true")).toBool());
        QTRY_VERIFY(shell(QStringLiteral("reviewStrip.confirming")).toBool());
        QCOMPARE(textAt(0), std::u8string(u8"mine"));
        QVERIFY(application->review()->undoLine(true));
        QCOMPARE(textAt(0), std::u8string(u8"first"));
    }

    void undoOnAChangeRowWithALineEditedSinceAsksFirst()
    {
        const auto lines = session().document().lines();
        const auto first = lines[0]->id, second = lines[1]->id;
        QVERIFY(call("document.apply", QStringLiteral(R"({"revision": %1, "name": "Tightened both", "edits": [
            {"op": "set_line", "line": %2, "fields": {"text": "one"}},
            {"op": "set_line", "line": %3, "fields": {"text": "two"}}]})")
                                           .arg(session().revision())
                                           .arg(first.value)
                                           .arg(second.value)
                                           .toUtf8()
                                           .constData(),
                     reviewedAi()));
        QVERIFY(select(first));
        application->editor().textEdited(QStringLiteral("mine"), 4);
        QVERIFY(application->editor().commitFromField(false));
        QCOMPARE(textAt(0), std::u8string(u8"mine"));
        QCOMPARE(reviewRoleAt(0), int(ui::LineTableModel::ReviewState::EditedSince));
        QCOMPARE(application->review()->waiting(), 2);

        QVERIFY(shell(QStringLiteral("root.showPanel(reviewDock), reviewDock.isOpen")).toBool());
        QTRY_VERIFY(changeRowUndo());
        const auto steps = session().historySize();
        QVERIFY(QMetaObject::invokeMethod(changeRowUndo(), "click"));
        QTRY_COMPARE(visibleNamed(QStringLiteral("reviewConfirmChange")).size(), 1);
        QCOMPARE(visibleNamed(QStringLiteral("reviewConfirmChange")).front()->property("text").toString(),
                 QStringLiteral("You changed 1 line(s) after this change. Undo puts the whole change back as it was "
                                "before the AI, which drops your edits."));
        QCOMPARE(session().historySize(), steps);
        QVERIFY(visibleNamed(QStringLiteral("reviewConfirm")).isEmpty());
        shoot(QStringLiteral("review-change-row-confirm"));

        QVERIFY(clickVisible(QStringLiteral("reviewConfirmChangeCancel")));
        QTRY_VERIFY(visibleNamed(QStringLiteral("reviewConfirmChange")).isEmpty());
        QCOMPARE(textAt(0), std::u8string(u8"mine"));
        QCOMPARE(textAt(1), std::u8string(u8"two"));
        QCOMPARE(session().historySize(), steps);
        QCOMPARE(application->review()->waiting(), 2);

        QVERIFY(QMetaObject::invokeMethod(changeRowUndo(), "click"));
        QTRY_COMPARE(visibleNamed(QStringLiteral("reviewConfirmChange")).size(), 1);
        QVERIFY(clickVisible(QStringLiteral("reviewConfirmChangeUndo")));
        QTRY_COMPARE(textAt(0), std::u8string(u8"first"));
        QCOMPARE(textAt(1), std::u8string(u8"second"));
        QCOMPARE(session().historySize(), steps + 1);
        QCOMPARE(session().history().back().name, std::string("Undo AI: Tightened both"));
        QCOMPARE(application->review()->waiting(), 0);
        QVERIFY(visibleNamed(QStringLiteral("reviewConfirmChange")).isEmpty());
    }

    void restoringACheckpointUndoesTheTurnKeptChangesToo()
    {
        const auto lines = session().document().lines();
        const auto first = lines[0]->id, second = lines[1]->id;
        QVERIFY(aiWrites(first, "one"));
        QVERIFY(aiWrites(second, "two"));
        QVERIFY(select(first));
        application->review()->keepLine();
        QCOMPARE(application->review()->waiting(), 1);
        const QVariantList turns = application->review()->turns();
        QCOMPARE(turns.size(), 1);
        const qulonglong turn = turns.front().toMap().value(QStringLiteral("turn")).toULongLong();
        const QVariantList checkpoint = application->review()->checkpoint(turn);
        QCOMPARE(checkpoint.size(), 1);
        QCOMPARE(checkpoint.front().toMap().value(QStringLiteral("lines")).toInt(), 2);
        QVERIFY(application->review()->turnBefore(int(session().historySize()) - 2) == 1);

        QVERIFY(application->review()->restore(turn, false));
        QCOMPARE(textAt(0), std::u8string(u8"first"));
        QCOMPARE(textAt(1), std::u8string(u8"second"));
        QCOMPARE(session().history().back().name, std::string("Restore checkpoint before turn 1"));
    }

    void withAiOffTheReviewCommandsAndPanelAreGone()
    {
        QCOMPARE(application->hotkeys().accelOf(QStringLiteral("GLOBAL_KEEP_AI_CHANGE"), application::GlobalHotkey),
                 QStringLiteral("Ctrl-Shift-Enter"));
        QVERIFY(reviewMenuShown());
        QVERIFY(shell(QStringLiteral("root.builtInDocks.indexOf(reviewDock) >= 0")).toBool());

        application->settingsStore()->set(app::AiFeatures::kOffSetting, true);
        QVERIFY(!application->review()->on());
        QVERIFY(application->hotkeys().accelOf(QStringLiteral("GLOBAL_KEEP_AI_CHANGE"), application::GlobalHotkey).isEmpty());
        for (const QVariant &shortcut : application->hotkeys().globalShortcuts()) {
            const QString symbol = shortcut.toMap().value(QStringLiteral("symbol")).toString();
            QVERIFY2(!application::aiCommand(application::hotkeyIdOf(symbol.toStdString())), qPrintable(symbol));
        }
        application->hotkeys().beginOptions();
        for (const QVariant &row : application->hotkeys().rows())
            QVERIFY(!row.toMap().value(QStringLiteral("text")).toString().contains(QStringLiteral("AI change")));
        QTRY_VERIFY(!reviewMenuShown());
        QVERIFY(shell(QStringLiteral("root.builtInDocks.indexOf(reviewDock) < 0")).toBool());

        const auto first = session().document().lines().front()->id;
        QVERIFY(aiWrites(first, "changed"));
        QCOMPARE(reviewRoleAt(0), int(ui::LineTableModel::ReviewState::None));

        application->settingsStore()->set(app::AiFeatures::kOffSetting, false);
        QCOMPARE(application->hotkeys().accelOf(QStringLiteral("GLOBAL_KEEP_AI_CHANGE"), application::GlobalHotkey),
                 QStringLiteral("Ctrl-Shift-Enter"));
        QTRY_VERIFY(reviewMenuShown());
        QCOMPARE(reviewRoleAt(0), int(ui::LineTableModel::ReviewState::Waiting));
    }

    void aStaleRevisionIsRefused()
    {
        const auto revision = session().revision();
        QVERIFY(call("document.apply", QStringLiteral(R"({"revision": %1, "name": "One", "edits": [
            {"op": "set_info", "key": "Title", "value": "one"}]})")
                                           .arg(revision)
                                           .toUtf8()
                                           .constData()));
        const auto stale = call("document.apply", QStringLiteral(R"({"revision": %1, "name": "Two", "edits": [
            {"op": "set_info", "key": "Title", "value": "two"}]})")
                                                      .arg(revision)
                                                      .toUtf8()
                                                      .constData());
        QVERIFY(!stale);
        QCOMPARE(stale.error().code, std::string(api::errors::kStaleRevision));
    }

    void selectionMovesTheGridAndTheGridIsHeard()
    {
        const auto second = (*std::next(session().document().lines().begin()))->id;
        QVERIFY(call("selection.set",
                     QStringLiteral(R"({"selected": [%1]})").arg(second.value).toUtf8().constData()));
        QCOMPARE(session().selection().active, std::optional(second));
        QVERIFY(heardEvent("selection.changed"));

        heard.clear();
        const auto first = session().document().lines().front()->id;
        application->moveActiveLine(first.value);
        QCOMPARE(session().selection().active, std::optional(first));
        QVERIFY(heardEvent("selection.changed"));
    }

    void panelsOpenAndCloseThroughTheShell()
    {
        const auto listed = call("panels.list", "{}");
        QVERIFY(listed);
        bool grid = false;
        for (const api::Json &panel : listed->find("panels")->asArray())
            grid = grid || panel.find("panel")->asString() == "Grid";
        QVERIFY(grid);

        QVERIFY(call("panels.open", R"({"panel": "Log"})"));
        QTRY_VERIFY(shell(QStringLiteral("logDock.isOpen")).toBool());
        QVERIFY(heardEvent("panel.changed"));
        QVERIFY(call("panels.close", R"({"panel": "Log"})"));
        QTRY_VERIFY(!shell(QStringLiteral("logDock.isOpen")).toBool());

        const auto missing = call("panels.open", R"({"panel": "Nowhere"})");
        QVERIFY(!missing);
        QCOMPARE(missing.error().code, std::string(api::errors::kNotFound));
    }

    void grantedFilesAreReadAndWrittenOnDisk()
    {
        const QString path = root.filePath(QStringLiteral("notes.txt"));
        QFile file(path);
        QVERIFY(file.open(QIODevice::WriteOnly));
        file.write("before");
        file.close();
        QCOMPARE(hikariApi().grantFile("test.ai", path.toStdString(), true), std::string("f1"));
        const auto read = call("files.read", R"({"file": "f1"})");
        QVERIFY(read);
        QCOMPARE(read->find("data")->asString(), std::string("before"));
        QVERIFY(call("files.write", R"({"file": "f1", "data": "after"})"));
        QVERIFY(file.open(QIODevice::ReadOnly));
        QCOMPARE(file.readAll(), QByteArray("after"));
    }

    void withoutMediaVideoAndAudioAreClosed()
    {
        const auto video = call("video.info", "{}");
        QVERIFY(video);
        QVERIFY(*video == *api::Json::parse(R"({"open": false})"));
        const auto audio = call("audio.info", "{}");
        QVERIFY(audio);
        QVERIFY(*audio == *api::Json::parse(R"({"open": false})"));
    }

    void oneLineIsDrawnApartFromTheVideosSubtitles()
    {
        application->video().openVideo(QStringLiteral("?dummy:25.000000:250:320:180:47:163:254:"));
        QTRY_VERIFY_WITH_TIMEOUT(application->video().hasVideo(), 20000);
        const auto first = session().document().lines().front()->id;
        const auto box = call("document.apply", QStringLiteral(R"({"revision": %1, "name": "Box", "edits": [
            {"op": "set_line", "line": %2, "fields": {"text": "{\\pos(20,20)\\an7\\bord0\\shad0\\p1}m 0 0 l 60 0 60 40 0 40"}}]})")
                                                    .arg(session().revision())
                                                    .arg(first.value)
                                                    .toUtf8()
                                                    .constData());
        QVERIFY2(box, box ? "" : box.error().message.c_str());
        QTest::qWait(100);
        const std::uint64_t videoScripts = application->video().session().subtitleUpdates();

        const auto ink = call("video.ink_bounds", QStringLiteral(R"({"frame": 0, "line": %1})").arg(first.value).toUtf8().constData());
        QVERIFY2(ink, ink ? "" : ink.error().message.c_str());
        const api::Json &bounds = *ink->find("bounds");
        QVERIFY(bounds.isObject());
        const int x0 = int(bounds.find("x")->asInt()), y0 = int(bounds.find("y")->asInt());
        const int x1 = x0 + int(bounds.find("width")->asInt()), y1 = y0 + int(bounds.find("height")->asInt());
        QVERIFY(x1 <= 320 && y1 <= 180 && x1 - x0 > 4 && y1 - y0 > 4);
        const auto second = session().document().lines()[1]->id;
        QVERIFY(*call("video.ink_bounds", QStringLiteral(R"({"frame": 0, "line": %1})").arg(second.value).toUtf8().constData())
                     ->find("bounds") == api::Json());

        const auto frameOf = [this](const QString &params) {
            std::optional<api::Result> answer;
            hikariApi().call(assistant(), "video.frame", *api::Json::parse(params.toStdString()),
                             [&](api::Result r) { answer = std::move(r); });
            QTest::qWaitFor([&] { return answer.has_value(); }, 20000);
            return answer && *answer ? QByteArray::fromBase64(QByteArray::fromStdString((*answer)->find("data")->asString()))
                                     : QByteArray();
        };
        const QByteArray drawn = frameOf(QStringLiteral(R"({"frame": 0, "line": %1, "maxEdge": 4096})").arg(first.value));
        const QByteArray bare = frameOf(QStringLiteral(R"({"frame": 0, "subtitles": false, "maxEdge": 4096})"));
        QCOMPARE(drawn.size(), 320 * 180 * 4);
        QCOMPARE(bare.size(), drawn.size());
        int inside = 0;
        for (int y = 0; y < 180; ++y)
            for (int x = 0; x < 320; ++x) {
                const bool same = drawn.mid((y * 320 + x) * 4, 4) == bare.mid((y * 320 + x) * 4, 4);
                if (x >= x0 && x < x1 && y >= y0 && y < y1)
                    inside += same ? 0 : 1;
                else
                    QVERIFY2(same, qPrintable(QStringLiteral("%1,%2").arg(x).arg(y)));
            }
        QVERIFY(inside > 0);

        std::optional<api::Result> sampled;
        hikariApi().call(assistant(), "video.colours", *api::Json::parse(R"({"frame": 0, "points": [{"x": 300, "y": 170}]})"),
                         [&](api::Result r) { sampled = std::move(r); });
        QTRY_VERIFY_WITH_TIMEOUT(sampled.has_value(), 20000);
        QVERIFY(*sampled);
        const auto *pixel = reinterpret_cast<const unsigned char *>(bare.constData()) + (170 * 320 + 300) * 4;
        QCOMPARE(QString::fromStdString((*sampled)->find("colours")->asArray().front().find("colour")->asString()),
                 QStringLiteral("&H%1%2%3&").arg(pixel[0], 2, 16, QLatin1Char('0')).arg(pixel[1], 2, 16, QLatin1Char('0'))
                     .arg(pixel[2], 2, 16, QLatin1Char('0')).toUpper());
        QCOMPARE(application->video().session().subtitleUpdates(), videoScripts);
    }

    void aUserCommandIsHeard()
    {
        shell(QStringLiteral("root.globalActions().GLOBAL_ABOUT.trigger()"));
        QVERIFY(heardEvent("command.ran"));
    }

    void anAiFileWriteWaitsInTheReviewPanelUntilKept()
    {
        writeFile(projectFile(QStringLiteral("notes.txt")), "one\ntwo\n");
        QVERIFY(call("files.write", R"({"folder": "project", "path": "notes.txt", "data": "one\n2\n"})", projectAi()));
        QVERIFY(call("files.write", R"({"folder": "project", "path": "plan/new.md", "data": "a\nb\n"})", projectAi()));
        QCOMPARE(readFile(projectFile(QStringLiteral("notes.txt"))), QByteArray("one\ntwo\n"));
        QVERIFY(!QFile::exists(projectFile(QStringLiteral("plan/new.md"))));
        QTRY_COMPARE(application->review()->waiting(), 2);
        QCOMPARE(application->review()->waitingFiles(), (QStringList{QStringLiteral("notes.txt"), QStringLiteral("plan/new.md")}));
        const QVariantList rows = fileRows();
        QCOMPARE(rows.size(), 2);
        QCOMPARE(rows[0].toMap().value(QStringLiteral("detail")).toString(), QStringLiteral("Changed, +1 −1 lines"));
        QCOMPARE(rows[1].toMap().value(QStringLiteral("detail")).toString(), QStringLiteral("New file, 2 line(s)"));
        QVERIFY(rows[1].toMap().value(QStringLiteral("isNew")).toBool());
        QTRY_COMPARE(shell(QStringLiteral("statusStrip.reviewText")).toString(), QStringLiteral("2 AI change(s) to review"));

        QVERIFY(shell(QStringLiteral("root.showPanel(reviewDock), reviewDock.isOpen")).toBool());
        QTRY_COMPARE(visibleNamed(QStringLiteral("reviewFile")).size(), 2);
        QVERIFY(QMetaObject::invokeMethod(visibleNamed(QStringLiteral("reviewFile")).front(), "click"));
        QTRY_COMPARE(visibleNamed(QStringLiteral("reviewFileDiff")).size(), 1);
        const QVariantMap diff = application->review()->fileDiff(rows[0].toMap().value(QStringLiteral("file")).toULongLong());
        QVERIFY(diff.value(QStringLiteral("text")).toBool());
        QCOMPARE(diff.value(QStringLiteral("lines")).toList().size(), 3);
        shoot(QStringLiteral("pj7c-review-files"));

        QCOMPARE(application->review()->keepFile(rows[0].toMap().value(QStringLiteral("file")).toULongLong(), false), app::ReviewController::KeptFile::Kept);
        QCOMPARE(readFile(projectFile(QStringLiteral("notes.txt"))), QByteArray("one\n2\n"));
        application->review()->undoFile(rows[1].toMap().value(QStringLiteral("file")).toULongLong());
        QTRY_COMPARE(application->review()->waiting(), 0);
        QVERIFY(!QFile::exists(projectFile(QStringLiteral("plan/new.md"))));
        QTRY_COMPARE(visibleNamed(QStringLiteral("reviewFile")).size(), 0);
    }

    void keepingAFileChangedOnDiskAsksFirst()
    {
        writeFile(projectFile(QStringLiteral("notes.txt")), "one\n");
        QVERIFY(call("files.write", R"({"folder": "project", "path": "notes.txt", "data": "ai\n"})", projectAi()));
        writeFile(projectFile(QStringLiteral("notes.txt")), "mine\n");
        QVERIFY(shell(QStringLiteral("root.showPanel(reviewDock), reviewDock.isOpen")).toBool());
        QTRY_COMPARE(visibleNamed(QStringLiteral("reviewFile")).size(), 1);
        QTRY_VERIFY(fileRows().value(0).toMap().value(QStringLiteral("changedOnDisk")).toBool());
        QVERIFY(shell(QStringLiteral("reviewPanel.bodyItem.keepFile(%1, false), true")
                          .arg(fileRows().value(0).toMap().value(QStringLiteral("file")).toULongLong()))
                    .toBool());
        QTRY_COMPARE(visibleNamed(QStringLiteral("reviewConfirmFile")).size(), 1);
        QCOMPARE(readFile(projectFile(QStringLiteral("notes.txt"))), QByteArray("mine\n"));
        QVERIFY(clickVisible(QStringLiteral("reviewKeepFileAnyway")));
        QTRY_COMPARE(readFile(projectFile(QStringLiteral("notes.txt"))), QByteArray("ai\n"));
        QTRY_COMPARE(application->review()->waiting(), 0);
    }

    void keepAllAndUndoAllIncludeFiles()
    {
        const auto first = session().document().lines().front()->id;
        QVERIFY(aiWrites(first, "changed"));
        QVERIFY(call("files.write", R"({"folder": "project", "path": "a.txt", "data": "a"})", projectAi()));
        QTRY_COMPARE(application->review()->waiting(), 2);
        application->review()->keep(0, -1);
        QTRY_COMPARE(application->review()->waiting(), 0);
        QCOMPARE(readFile(projectFile(QStringLiteral("a.txt"))), QByteArray("a"));

        QVERIFY(call("files.write", R"({"folder": "project", "path": "b.txt", "data": "b"})", projectAi()));
        QTRY_COMPARE(application->review()->waiting(), 1);
        QVERIFY(application->review()->undo(0, -1, false));
        QTRY_COMPARE(application->review()->waiting(), 0);
        QVERIFY(!QFile::exists(projectFile(QStringLiteral("b.txt"))));
    }

    void restoringACheckpointPutsKeptFilesBackAndDropsStagedOnes()
    {
        writeFile(projectFile(QStringLiteral("notes.txt")), "before\n");
        QVERIFY(call("files.write", R"({"folder": "project", "path": "notes.txt", "data": "kept\n"})", projectAi()));
        QVERIFY(call("files.write", R"({"folder": "project", "path": "staged.txt", "data": "s"})", projectAi()));
        const qulonglong turn = application->review()->turns().value(0).toMap().value(QStringLiteral("turn")).toULongLong();
        application->review()->keepFile(fileRows().value(0).toMap().value(QStringLiteral("file")).toULongLong(), false);
        QCOMPARE(readFile(projectFile(QStringLiteral("notes.txt"))), QByteArray("kept\n"));
        const QVariantList documents = application->review()->checkpoint(turn);
        QCOMPARE(documents.size(), 1);
        QCOMPARE(documents[0].toMap().value(QStringLiteral("files")).toInt(), 2);
        QVERIFY(application->review()->restore(turn, false));
        QCOMPARE(readFile(projectFile(QStringLiteral("notes.txt"))), QByteArray("before\n"));
        QTRY_COMPARE(application->review()->waiting(), 0);
        QVERIFY(!QFile::exists(projectFile(QStringLiteral("staged.txt"))));
    }

    void quittingWithStagedFilesAsksFirst()
    {
        for (int i = 0; i < 12; ++i)
            QVERIFY(call("files.write",
                         QStringLiteral(R"({"folder": "project", "path": "f%1.txt", "data": "x"})").arg(i, 2, 10, QLatin1Char('0'))
                             .toUtf8()
                             .constData(),
                         projectAi()));
        QTRY_COMPARE(application->review()->waitingFiles().size(), 12);
        QVERIFY(shell(QStringLiteral("root.askAboutAiFiles()")).toBool());
        QTRY_VERIFY(shell(QStringLiteral("root.messages.current !== null")).toBool());
        QCOMPARE(shell(QStringLiteral("root.messages.current.options.text")).toString(),
                 QStringLiteral("Keep the AI’s file changes?"));
        const QString detail = shell(QStringLiteral("root.messages.current.options.detail")).toString();
        QVERIFY(detail.startsWith(QStringLiteral("f00.txt\nf01.txt")));
        QVERIFY(detail.endsWith(QStringLiteral("f09.txt\nand 2 more")));
        QCOMPARE(shell(QStringLiteral("root.messages.current.options.choices.map(c => c.id).join()")).toString(),
                 QStringLiteral("keep,discard,cancel"));
        QVERIFY(shell(QStringLiteral("root.messages.box.answer('cancel'), true")).toBool());
        QTRY_VERIFY(shell(QStringLiteral("root.messages.current === null")).toBool());
        QCOMPARE(application->review()->waitingFiles().size(), 12);
        QVERIFY(window()->isVisible());
        QVERIFY(!QFile::exists(projectFile(QStringLiteral("f00.txt"))));
    }
};

QTEST_MAIN(ApiHostTest)
#include "api_host_tests.moc"
