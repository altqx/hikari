#include "hikari/app/application.h"
#include "hikari/app/crash_record.h"
#include "hikari/application/edit_session.h"

#include "analytics_endpoint.h"
#include "docking.h"
#include "settings_store.h"
#include "theme.h"

#include <QDir>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QQmlApplicationEngine>
#include <QQmlExpression>
#include <QQuickItem>
#include <QQuickWindow>
#include <QScopeGuard>
#include <QTemporaryDir>
#include <QUrlQuery>
#include <QtQuickTest/quicktest.h>
#include <QtTest>

#include <functional>
#include <memory>

using namespace hikari;
namespace crash = hikari::app::crash;

namespace {

QByteArray crashRecordText()
{
    return "hikari-crash 1\nversion " HIKARI_VERSION "\ntype SIGSEGV\nmechanism signal\n"
           "frame hikarisub 0x1f3a2c\nframe libQt6Core.so.6 0x2c41b8\nframe other 0x4d2a0\n";
}

}

class CrashReportSessionTest : public QObject {
    Q_OBJECT
    QTemporaryDir root;
    QString folder;
    QList<QUrl> opened;
    QStringList copied;
    std::unique_ptr<test::AnalyticsEndpoint> endpoint;
    std::unique_ptr<app::Application> application;
    std::unique_ptr<QQmlApplicationEngine> engine;

    QQuickWindow *window() const { return qobject_cast<QQuickWindow *>(engine->rootObjects().first()); }
    QString path(const char *name) const { return folder + u'/' + QLatin1String(name); }
    void start(const std::function<void(app::Application &)> &before = {})
    {
        endpoint = std::make_unique<test::AnalyticsEndpoint>();
        QVERIFY(endpoint->listening());
        app::Application::Options options;
        options.settingsFile = path("settings.toml");
        options.playbackAudio = false;
        options.analytics.key = QStringLiteral("phc_test");
        options.analytics.endpoint = endpoint->url();
        options.analytics.queueFile = path("analytics-queue.json");
        options.analytics.version = QStringLiteral(HIKARI_VERSION);
        options.analytics.firstFlushMs = 60 * 60 * 1000;
        options.crashReports.crashRecord = path("crash-record.txt");
        options.crashReports.freezeRecord = path("hang-record.txt");
        options.crashReports.pendingFile = path("crash-report.json");
        options.crashReports.logTail = path("log-tail.txt");
        options.crashReports.attachments = path("issue-report");
        options.crashReports.version = QStringLiteral(HIKARI_VERSION);
        options.crashReports.openUrl = [this](const QUrl &url) {
            opened << url;
            return true;
        };
        options.crashReports.copy = [this](const QString &text) { copied << text; };
        application = std::make_unique<app::Application>(options);
        if (before)
            before(*application);
        engine = std::make_unique<QQmlApplicationEngine>();
        QVERIFY(ui::attachDocking(*engine));
        engine->setInitialProperties(application->qmlProperties());
        engine->loadFromModule("Hikari.Ui", "Main");
        QVERIFY(!engine->rootObjects().isEmpty());
        QVERIFY(QMetaObject::invokeMethod(engine->rootObjects().first(), "buildMenus"));
        QVERIFY(QMetaObject::invokeMethod(engine->rootObjects().first(), "buildPanelBodies"));
        QVERIFY(QTest::qWaitForWindowExposed(window()));
        QTRY_VERIFY(window()->property("arrangementSettled").toBool());
        application->crashReports().started(QStringLiteral("appimage"), 1, 1.0, QStringLiteral("typesetting"));
    }
    void writeRecord(const char *name, const QByteArray &text)
    {
        QFile f(path(name));
        QVERIFY(f.open(QIODevice::WriteOnly));
        f.write(text);
    }
    QQuickWindow *dialog(const char *name) const
    {
        return window()->findChild<QQuickWindow *>(QLatin1String(name));
    }
    static QQuickItem *findItem(QQuickItem *from, const QString &name)
    {
        if (from->objectName() == name)
            return from;
        for (QQuickItem *child : from->childItems())
            if (QQuickItem *found = findItem(child, name))
                return found;
        return nullptr;
    }
    QQuickItem *in(QQuickWindow *window, const char *name) const
    {
        return window ? findItem(window->contentItem(), QLatin1String(name)) : nullptr;
    }
    bool click(QQuickWindow *window, const char *name) const
    {
        QQuickItem *button = in(window, name);
        return button && button->isVisible() && QMetaObject::invokeMethod(button, "click");
    }
    QVariant shell(const QString &code)
    {
        QQmlExpression expression(qmlContext(window()), window(), code);
        const QVariant out = expression.evaluate();
        if (expression.hasError())
            qWarning() << expression.error();
        return out;
    }
    void shoot(QQuickWindow *shown, const QString &name)
    {
        const QString out = qEnvironmentVariable("HIKARI_SURFACE_SHOT_DIR");
        if (out.isEmpty())
            return;
        QVERIFY(QDir().mkpath(out));
        auto restore = qScopeGuard([] { ui::theme::endPreview(); });
        for (const auto code : ui::theme::kCodes) {
            ui::theme::preview({{QStringLiteral("appearance.theme"), ui::theme::codeName(code)},
                                {QStringLiteral("appearance.followSystem"), false}});
            QQuickTest::qWaitForPolish(shown);
            QTest::qWait(200);
            QVERIFY(shown->grabWindow().save(out + u'/' + name + u'-' + ui::theme::codeName(code) +
                                             QStringLiteral(".png")));
        }
    }
    QStringList eventNames() const
    {
        QStringList names;
        for (const auto &e : endpoint->events())
            names << e.toObject().value(QStringLiteral("event")).toString();
        return names;
    }

private slots:
    void initTestCase() { QVERIFY(root.isValid()); }
    void init()
    {
        folder = root.filePath(QStringLiteral("profile"));
        QDir(folder).removeRecursively();
        QVERIFY(QDir().mkpath(folder));
        opened.clear();
        copied.clear();
    }
    void cleanup()
    {
        engine.reset();
        application.reset();
        endpoint.reset();
    }

    void crashWindowSendsOnlyOnSendReport()
    {
        writeRecord("crash-record.txt", crashRecordText());
        start([](app::Application &a) { a.settingsStore()->setValue(QStringLiteral("privacy.usageData"), false); });
        QQuickWindow *report = dialog("crashReport");
        QVERIFY(report);
        QTRY_VERIFY(report->isVisible());
        QCOMPARE(report->title(), QStringLiteral("HikariSub closed unexpectedly"));
        QVERIFY(in(report, "crashReportHeadline")->property("text").toString().startsWith(QStringLiteral("HikariSub crashed ")));
        QVERIFY(in(report, "crashReportSend")->isVisible());
        QVERIFY(!in(report, "crashReportText")->isVisible());
        in(report, "crashReportNote")->setProperty("text", QStringLiteral("I had just switched to the Perspective tool."));
        report->setProperty("expanded", true);
        QTRY_VERIFY(in(report, "crashReportText")->isVisible());
        const QString shown = in(report, "crashReportText")->property("text").toString();
        QVERIFY2(shown.startsWith(QStringLiteral("Note\n  I had just switched")), qPrintable(shown));
        QVERIFY(shown.contains(QStringLiteral("SIGSEGV (signal) in " HIKARI_VERSION)));
        QVERIFY(shown.contains(QStringLiteral("#0  hikarisub")));
        shoot(report, QStringLiteral("crash-report"));
        QTest::qWait(200);
        QVERIFY(endpoint->events().isEmpty());
        QVERIFY(click(report, "crashReportSend"));
        QTRY_COMPARE(eventNames(), (QStringList{QStringLiteral("$exception"), QStringLiteral("crash_report")}));
        QTRY_VERIFY(!report->isVisible());
        const QJsonObject sent = endpoint->events().at(1).toObject().value(QStringLiteral("properties")).toObject();
        QCOMPARE(sent.value(QStringLiteral("note")).toString(), QStringLiteral("I had just switched to the Perspective tool."));
        QTRY_COMPARE(shell(QStringLiteral("notices.entries.length > 0 ? notices.entries[0].title : ''")).toString(),
                     QStringLiteral("Crash report sent. Thank you."));
        QCOMPARE(application->crashReports().pending(), QString());
        QVERIFY(!QFile::exists(path("crash-report.json")));
        if (const QString out = qEnvironmentVariable("HIKARI_CRASH_PAYLOAD_OUT"); !out.isEmpty()) {
            QFile f(out);
            QVERIFY(f.open(QIODevice::WriteOnly));
            f.write(QJsonDocument(endpoint->events()).toJson(QJsonDocument::Indented));
        }
    }

    void dontSendSendsNothing()
    {
        writeRecord("crash-record.txt", crashRecordText());
        start([](app::Application &a) { a.settingsStore()->setValue(QStringLiteral("privacy.usageData"), false); });
        QQuickWindow *report = dialog("crashReport");
        QTRY_VERIFY(report->isVisible());
        QVERIFY(click(report, "crashReportDontSend"));
        QTRY_VERIFY(!report->isVisible());
        QCOMPARE(application->crashReports().pending(), QString());
        QVERIFY(!QFile::exists(path("crash-report.json")));
        QVERIFY(!QFile::exists(path("crash-record.txt")));
        QTest::qWait(300);
        QVERIFY(endpoint->events().isEmpty());
        QVERIFY(opened.isEmpty());
    }

    void openGitHubIssueOpensTheBugForm()
    {
        writeRecord("crash-record.txt", crashRecordText());
        start([](app::Application &a) { a.settingsStore()->setValue(QStringLiteral("privacy.usageData"), false); });
        QQuickWindow *report = dialog("crashReport");
        QTRY_VERIFY(report->isVisible());
        QVERIFY(click(report, "crashReportGitHub"));
        QTRY_VERIFY(!report->isVisible());
        QCOMPARE(opened.size(), 1);
        const QUrlQuery query(opened.first());
        QCOMPARE(query.queryItemValue(QStringLiteral("template")), QStringLiteral("bug.yml"));
        QVERIFY(query.queryItemValue(QStringLiteral("crash-report"), QUrl::FullyDecoded).contains(QStringLiteral("SIGSEGV")));
        QTest::qWait(300);
        QVERIFY(endpoint->events().isEmpty());
    }

    void alwaysSendOpensNoWindow()
    {
        writeRecord("crash-record.txt", crashRecordText());
        start([](app::Application &a) {
            a.settingsStore()->setValue(QStringLiteral("privacy.usageData"), false);
            a.settingsStore()->setValue(QStringLiteral("privacy.alwaysSendCrashReports"), true);
        });
        QTRY_COMPARE(eventNames(), (QStringList{QStringLiteral("$exception"), QStringLiteral("crash_report")}));
        QQuickWindow *report = dialog("crashReport");
        QVERIFY(report && !report->isVisible());
        QTRY_COMPARE(shell(QStringLiteral("notices.entries.length > 0 ? notices.entries[0].title : ''")).toString(),
                     QStringLiteral("HikariSub closed unexpectedly. A crash report was sent."));
        shell(QStringLiteral("notices.entries[0].actions[0].run()"));
        QTRY_VERIFY(report->isVisible());
        QVERIFY(in(report, "crashReportClose")->isVisible());
        QVERIFY(!in(report, "crashReportSend")->isVisible());
        QVERIFY(in(report, "crashReportText")->property("text").toString().contains(QStringLiteral("SIGSEGV")));
        report->close();
    }

    void freezeNoticeOpensReportAFreeze()
    {
        start();
        crash::Record record;
        record.version = QStringLiteral(HIKARI_VERSION);
        record.type = QString::fromLatin1(crash::kFreezeType);
        record.mechanism = QStringLiteral("watchdog");
        record.seconds = 12;
        record.frames = {{QStringLiteral("libc.so.6"), 0x10b2fd}, {QStringLiteral("hikarisub"), 0x31c0a8}};
        application->crashReports().freezeRecovered(record);
        QTRY_COMPARE(shell(QStringLiteral("notices.entries.length > 0 ? notices.entries[0].title : ''")).toString(),
                     QStringLiteral("HikariSub stopped responding for 12 seconds"));
        QCOMPARE(shell(QStringLiteral("notices.entries[0].severity")).toString(), QStringLiteral("warning"));
        shell(QStringLiteral("notices.entries[0].actions[0].run()"));
        QQuickWindow *report = dialog("crashReport");
        QTRY_VERIFY(report->isVisible());
        QCOMPARE(report->title(), QStringLiteral("Report a freeze"));
        QVERIFY(in(report, "crashReportHeadline")->property("text").toString().startsWith(
            QStringLiteral("HikariSub stopped responding for 12 seconds")));
        report->setProperty("expanded", true);
        QTRY_VERIFY(in(report, "crashReportText")->property("text").toString().contains(
            QStringLiteral("The window did not respond for 12 s")));
        shoot(report, QStringLiteral("freeze-report"));
        QVERIFY(click(report, "crashReportDontSend"));
        QTRY_VERIFY(!report->isVisible());
        QVERIFY(!application->crashReports().freezeOffered());
    }

    void settingsUpdatesScreenshots()
    {
        if (qEnvironmentVariable("HIKARI_SURFACE_SHOT_DIR").isEmpty())
            QSKIP("HIKARI_SURFACE_SHOT_DIR is not set");
        start();
        QVERIFY(QMetaObject::invokeMethod(window(), "openSettings", Q_ARG(QVariant, QStringLiteral("updates.privacy")),
                                          Q_ARG(QVariant, QVariant())));
        QQuickWindow *settings = dialog("settingsDialog");
        QVERIFY(settings);
        QTRY_VERIFY(settings->isVisible());
        settings->resize(960, 1000);
        QTRY_VERIFY(in(settings, "setting_privacy.alwaysSendCrashReports")
                    && in(settings, "setting_privacy.alwaysSendCrashReports")->isVisible());
        QTest::qWait(400);
        shoot(settings, QStringLiteral("settings-updates"));
    }

    void theScrubbedTextsFollowEveryChangeToTheOpenFiles()
    {
        const auto writeAss = [this](const char *name, const char *text) {
            writeRecord(name, QByteArray("[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, "
                                         "Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,"
                                         "0:00:01.00,Default,,0,0,0,,") +
                                  text + '\n');
        };
        const auto u8 = [](const char *text) { return std::u8string(reinterpret_cast<const char8_t *>(text)); };
        writeAss("known.ass", "first secret line");
        writeAss("second.ass", "second file secret");
        start();
        auto &files = application->files();
        const auto scrubbed = [this](const char *text) {
            application->log().log(QStringLiteral("quoted: ") + QLatin1String(text));
            const QString last = application->crashReports().logTail().constLast();
            if (!last.endsWith(QStringLiteral("quoted: ‹text›")))
                qWarning().noquote() << "not scrubbed:" << last;
            return last.endsWith(QStringLiteral("quoted: ‹text›"));
        };
        QVERIFY(application->openFile(path("known.ass")));
        const auto known = application->workspace().documents().back();
        QVERIFY(scrubbed("first secret line"));

        writeAss("known.ass", "reloaded secret two");
        auto staged = files.stageReload(known);
        QVERIFY(staged);
        QVERIFY(files.activate(std::move(*staged)));
        QVERIFY(scrubbed("reloaded secret two"));

        const auto session = [&] { return files.session(known); };
        const core::LineId line = session()->document().lines().front()->id;
        QVERIFY(session()->editDraftText(line, u8("edited secret three")));
        QVERIFY(session()->commitDraft());
        QVERIFY(scrubbed("edited secret three"));
        QVERIFY(session()->editDraftText(line, u8("edited secret four")));
        QVERIFY(session()->commitDraft());
        QVERIFY(scrubbed("edited secret four"));
        QVERIFY(session()->undo());
        QVERIFY(scrubbed("edited secret three"));
        QVERIFY(session()->redo());
        QVERIFY(scrubbed("edited secret four"));

        QVERIFY(session()->run(application::Command{"Replace all", session()->revision(), {line},
                                                    [&](core::Document &d) {
                                                        return d.editLine(line, [&](core::LineRecord &l) {
                                                            l.text = u8("replaced secret five");
                                                        });
                                                    }}));
        QVERIFY(scrubbed("replaced secret five"));

        QVERIFY(application->openFile(path("second.ass")));
        const auto second = application->workspace().documents().back();
        QVERIFY(second.value != known.value);
        QVERIFY(scrubbed("second file secret"));
        application->selectTab(1);
        QCOMPARE(application->workspace().editingTarget()->value, second.value);
        QVERIFY(application->closeEditingTarget());
        QVERIFY(!files.session(second));
        QVERIFY(files.session(known));
        QVERIFY(!scrubbed("second file secret"));
    }

    void reportIssueOpensTheFilledForm()
    {
        start();
        auto *item = window()->findChild<QObject *>(QStringLiteral("reportIssueMenuItem"));
        QVERIFY(item);
        QVERIFY(QMetaObject::invokeMethod(item->property("action").value<QObject *>(), "trigger"));
        QQuickWindow *form = dialog("reportIssue");
        QVERIFY(form);
        QTRY_VERIFY(form->isVisible());
        // Windows can't remove the thumbnail while its loader thread holds it open: wait for Image.Ready (1).
        QTRY_COMPARE(in(form, "reportIssueThumbnail")->property("status").toInt(), 1);
        QVERIFY(!in(form, "reportIssueOpen")->isEnabled());
        in(form, "reportIssueTitle")->setProperty("text", QStringLiteral("The handles jump when zoomed"));
        in(form, "reportIssueFirst")->setProperty("text", QStringLiteral("Dragging a corner moves it twice as far."));
        in(form, "reportIssueSecond")->setProperty("text", QStringLiteral("1. Zoom to 200 %\n2. Drag a corner handle"));
        QVERIFY(in(form, "reportIssueOpen")->isEnabled());
        QVERIFY(in(form, "reportIssueWithLog")->property("checked").toBool());
        shoot(form, QStringLiteral("report-issue-bug"));
        QVERIFY(click(form, "reportIssueOpen"));
        QCOMPARE(opened.size(), 1);
        QUrlQuery query(opened.first());
        QCOMPARE(query.queryItemValue(QStringLiteral("template")), QStringLiteral("bug.yml"));
        QCOMPARE(query.queryItemValue(QStringLiteral("title"), QUrl::FullyDecoded), QStringLiteral("The handles jump when zoomed"));
        QCOMPARE(query.queryItemValue(QStringLiteral("steps"), QUrl::FullyDecoded),
                 QStringLiteral("1. Zoom to 200 %\n2. Drag a corner handle"));
        QVERIFY(query.queryItemValue(QStringLiteral("system"), QUrl::FullyDecoded).contains(QStringLiteral("HikariSub " HIKARI_VERSION)));
        QTRY_VERIFY(in(form, "reportIssueDone")->isVisible());
        QVERIFY(in(form, "reportIssueOpened")->isVisible());
        shoot(form, QStringLiteral("report-issue-finish"));
        QVERIFY(click(form, "reportIssueDone"));
        QTRY_VERIFY(!form->isVisible());
        QVERIFY2(!QDir(path("issue-report")).exists(),
                 qPrintable(QDir(path("issue-report")).entryList(QDir::AllEntries | QDir::NoDotAndDotDot).join(u' ')));

        QVERIFY(QMetaObject::invokeMethod(item->property("action").value<QObject *>(), "trigger"));
        QTRY_VERIFY(form->isVisible());
        QVERIFY(click(form, "reportIssueKind_feature"));
        QTRY_COMPARE(form->property("kind").toString(), QStringLiteral("feature"));
        QVERIFY(!in(form, "reportIssueWithLog")->isVisible());
        in(form, "reportIssueTitle")->setProperty("text", QStringLiteral("Snap handles to the grid"));
        in(form, "reportIssueFirst")->setProperty("text", QStringLiteral("A snap toggle."));
        shoot(form, QStringLiteral("report-issue-feature"));
        QVERIFY(click(form, "reportIssueOpen"));
        QCOMPARE(opened.size(), 2);
        query = QUrlQuery(opened.last());
        QCOMPARE(query.queryItemValue(QStringLiteral("template")), QStringLiteral("feature.yml"));
        QCOMPARE(query.queryItemValue(QStringLiteral("wanted"), QUrl::FullyDecoded), QStringLiteral("A snap toggle."));
        QVERIFY(!query.hasQueryItem(QStringLiteral("log")));
        QVERIFY(click(form, "reportIssueDone"));
        QTest::qWait(300);
        QVERIFY(!eventNames().contains(QStringLiteral("crash_report")));
    }
};

QTEST_MAIN(CrashReportSessionTest)
#include "crash_report_session_tests.moc"
