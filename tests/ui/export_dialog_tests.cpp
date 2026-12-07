#include "hikari/app/application.h"
#include "hikari/application/edit_session.h"
#include "hikari/core/export.h"
#include "hikari/core/srv3.h"

#include "docking.h"
#include "line_editor_controller.h"

#include <QFile>
#include <QQmlApplicationEngine>
#include <QQuickItem>
#include <QQuickWindow>
#include <QScopeGuard>
#include <QTemporaryDir>
#include <QtTest>

#include <algorithm>
#include <memory>

using namespace hikari;

namespace {

constexpr char kSubtitles[] =
    "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n"
    "[V4+ Styles]\n"
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, "
    "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, "
    "MarginR, MarginV, Encoding\n"
    "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00101010,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1\n\n"
    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}first{\\i0}\n"
    "Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,note\n"
    "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\clip(0,0,10,10)}second\n"
    "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\fad(100,100)\\frz10}third\n";

constexpr char kPlain[] =
    "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n"
    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n"
    "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,second\n"
    "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,third\n";

constexpr char kYouTube[] =
    "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n"
    "[V4+ Styles]\n"
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, "
    "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, "
    "MarginR, MarginV, Encoding\n"
    "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00101010,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1\n"
    "Style: Sign,Arial,48,&H00FFFFFF,&H000000FF,&H00101010,&H00000000,0,0,0,0,100,100,0,0,1,2,0,8,10,10,10,1\n"
    "Style: YTGlow,Arial,48,&H00FFFFFF,&H000000FF,&H00101010,&H00000000,0,0,0,0,100,100,0,0,1,0,2,2,10,10,10,1\n\n"
    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}ka{\\k50}ra\n"
    "Dialogue: 0,0:00:02.00,0:00:03.00,YTGlow,,0,0,0,,glow\n";

QString written(const QString &path, const char *text)
{
    QFile f(path);
    if (!f.open(QIODevice::WriteOnly))
        return {};
    f.write(text);
    return path;
}

QByteArray contents(const QString &path)
{
    QFile f(path);
    return f.open(QIODevice::ReadOnly) ? f.readAll() : QByteArray();
}

}

class ExportDialogTest : public QObject {
    Q_OBJECT
    QTemporaryDir dir;
    std::unique_ptr<app::Application> application;
    std::unique_ptr<QQmlApplicationEngine> engine;

    QQuickWindow *window() const { return qobject_cast<QQuickWindow *>(engine->rootObjects().first()); }
    QObject *dialog() const { return window()->findChild<QObject *>(QStringLiteral("exportDialog")); }
    template <typename T = QQuickItem> T *part(const char *name) const
    {
        return dialog()->findChild<T *>(QLatin1String(name));
    }
    static QQuickItem *findVisual(QQuickItem *from, const QString &name)
    {
        if (from->objectName() == name)
            return from;
        for (QQuickItem *child : from->childItems())
            if (QQuickItem *found = findVisual(child, name))
                return found;
        return nullptr;
    }
    application::EditSession *session() const
    {
        return application->files().session(*application->workspace().editingTarget());
    }
    bool targets(const QString &path)
    {
        const QString name = QFileInfo(path).fileName();
        const QVariantList tabs = application->tabs();
        for (int i = 0; i < tabs.size(); ++i)
            if (tabs[i].toMap().value(QStringLiteral("title")).toString().contains(name))
                application->selectTab(i);
        const QString base = QFileInfo(path).completeBaseName();
        return QTest::qWaitFor([&] { return application->exportSetup().value(QStringLiteral("name")).toString() == base; });
    }
    QString open(const char *name, const char *text = kSubtitles)
    {
        const QString path = written(dir.filePath(QLatin1String(name)), text);
        return application->openFile(path) && targets(path) ? path : QString();
    }
    void openDialog()
    {
        auto *item = window()->findChild<QObject *>(QStringLiteral("exportAsMenuItem"));
        QVERIFY(item);
        auto *action = item->property("action").value<QObject *>();
        QVERIFY(action && action->property("enabled").toBool());
        QVERIFY(QMetaObject::invokeMethod(action, "trigger"));
        QTRY_VERIFY(dialog() && dialog()->property("visible").toBool());
    }
    void choose(const char *format, const QString &path)
    {
        const QStringList ids{"srt", "vtt", "sbv", "text", "microdvd", "mpl2", "tmplayer", "ttml", "dfxp", "srv3"};
        part("exportFormat")->setProperty("currentIndex", ids.indexOf(QLatin1String(format)));
        part("exportDestination")->setProperty("text", path);
    }
    void run()
    {
        QVERIFY(part("exportRun")->property("enabled").toBool());
        QVERIFY(QMetaObject::invokeMethod(part("exportRun"), "click"));
    }

    QObject *steps() const { return part<QObject>("beforeExport"); }
    // Turns on one step of a new list with `settings` over its defaults.
    void addStep(const QString &id, const QVariantMap &settings = {})
    {
        QVERIFY(QMetaObject::invokeMethod(steps(), "addSteps"));
        const QVariantList list = steps()->property("steps").toList();
        int index = -1;
        for (int i = 0; i < list.size(); ++i)
            if (list[i].toMap().value(QStringLiteral("id")).toString() == id)
                index = i;
        QVERIFY(index >= 0);
        QVERIFY(QMetaObject::invokeMethod(steps(), "setOn", Q_ARG(QVariant, index), Q_ARG(QVariant, true)));
        for (auto it = settings.begin(); it != settings.end(); ++it)
            QVERIFY(QMetaObject::invokeMethod(steps(), "setSetting", Q_ARG(QVariant, index), Q_ARG(QVariant, it.key()),
                                              Q_ARG(QVariant, it.value())));
    }
    QVariantMap transformTo(double output)
    {
        return {{QStringLiteral("input"), 25}, {QStringLiteral("output"), QStringLiteral("constant")},
                {QStringLiteral("outputFps"), output}};
    }

private slots:
    void init()
    {
        app::Application::Options options;
        options.settingsFile = dir.filePath(QStringLiteral("settings.toml"));
        options.playbackAudio = false;
        application = std::make_unique<app::Application>(options);
        application->applySettings({{QStringLiteral("editor.spellchecker"), false}});
        engine = std::make_unique<QQmlApplicationEngine>();
        QVERIFY(ui::attachDocking(*engine));
        engine->setInitialProperties(application->qmlProperties());
        engine->loadFromModule("Hikari.Ui", "Main");
        QVERIFY(!engine->rootObjects().isEmpty());
        QVERIFY(QMetaObject::invokeMethod(engine->rootObjects().first(), "buildMenus"));
        QVERIFY(QMetaObject::invokeMethod(engine->rootObjects().first(), "buildPanelBodies"));
        QVERIFY(QTest::qWaitForWindowExposed(window()));
    }
    void cleanup()
    {
        application->endSession();
        engine.reset();
        application.reset();
        QFile::remove(dir.filePath(QStringLiteral("settings.toml")));
    }

    void exportAsComesRightAfterSaveAs()
    {
        auto *exportItem = window()->findChild<QObject *>(QStringLiteral("exportAsMenuItem"));
        auto *saveAs = window()->findChild<QObject *>(QStringLiteral("saveAsMenuItem"));
        QVERIFY(exportItem && saveAs);
        QCOMPARE(exportItem->property("command").toString(), QStringLiteral("GLOBAL_EXPORT_SUBS_AS"));
        QVERIFY(!exportItem->property("enabled").toBool());
        QVERIFY(!open("one.ass").isEmpty());
        QTRY_VERIFY(exportItem->property("enabled").toBool());
    }

    void writesACopyAndLeavesTheDocumentAsItWas()
    {
        const QString source = open("episode.ass");
        QVERIFY(!source.isEmpty());
        const auto revision = session()->revision();
        openDialog();
        QCOMPARE(part("exportDestination")->property("text").toString(), dir.filePath(QStringLiteral("episode.srt")));
        const QString out = dir.filePath(QStringLiteral("episode.vtt"));
        choose("vtt", out);
        part<QObject>("exportVttStyles")->setProperty("checked", false);
        run();
        QTRY_VERIFY(dialog()->property("reported").toBool());
        QCOMPARE(contents(out), QByteArray("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n<i>first</i>\n"
                                           "\n00:00:02.000 --> 00:00:03.000\nsecond\n"
                                           "\n00:00:03.000 --> 00:00:04.000\nthird\n"));
        QCOMPARE(part("exportSummary")->property("text").toString(), QStringLiteral("Saved. 2 lines lost something WebVTT can’t carry."));
        QCOMPARE(part("exportSkipped")->property("text").toString(), QStringLiteral("1 comment line skipped."));
        QCOMPARE(session()->revision(), revision);
        QCOMPARE(session()->document().format(), core::SubtitleFormat::Ass);
        QCOMPARE(contents(source), QByteArray(kSubtitles));
    }

    void theReportShowsEachLine()
    {
        QVERIFY(!open("report.ass").isEmpty());
        openDialog();
        choose("srt", dir.filePath(QStringLiteral("report.srt")));
        run();
        QTRY_VERIFY(dialog()->property("reported").toBool());
        const QVariantList notes = dialog()->property("report").toMap().value(QStringLiteral("notes")).toList();
        QCOMPARE(notes.size(), 2);
        QCOMPARE(notes[0].toMap().value(QStringLiteral("number")).toInt(), 3);
        QCOMPARE(notes[0].toMap().value(QStringLiteral("losses")).toString(), QStringLiteral("Clip removed"));
        QCOMPARE(notes[1].toMap().value(QStringLiteral("number")).toInt(), 4);
        QCOMPARE(notes[1].toMap().value(QStringLiteral("losses")).toString(),
                 QStringLiteral("Fade removed; Rotation or shearing removed"));
        QCOMPARE(part("exportSummary")->property("text").toString(), QStringLiteral("Saved. 2 lines lost something SRT can’t carry."));
        QStringList groups;
        for (const QVariant &row : dialog()->property("report").toMap().value(QStringLiteral("lost")).toList())
            groups << row.toMap().value(QStringLiteral("group")).toString() + QLatin1Char(':') +
                          row.toMap().value(QStringLiteral("number")).toString();
        QCOMPARE(groups, (QStringList{QStringLiteral("Clip · 1:3"), QStringLiteral("Fade · 1:4"), QStringLiteral("Rotation · 1:4")}));
        auto *list = part("exportNotes");
        QTRY_COMPARE(list->property("count").toInt(), 3);
        QQuickItem *row = nullptr;
        QTRY_VERIFY((row = [&]() -> QQuickItem * {
            for (QQuickItem *child : list->property("contentItem").value<QQuickItem *>()->childItems())
                if (child->property("index").toInt() == 1 && child->property("modelData").isValid())
                    return child;
            return nullptr;
        }()));
        QVERIFY(QMetaObject::invokeMethod(row, "clicked"));
        const auto lines = session()->document().lines();
        QTRY_COMPARE(session()->selection().active, std::optional(lines[3]->id));
    }

    void anExistingFileIsReplacedOnlyWhenAsked()
    {
        QVERIFY(!open("replace.ass").isEmpty());
        const QString out = written(dir.filePath(QStringLiteral("replace.txt")), "keep me");
        openDialog();
        choose("text", out);
        run();
        QObject *question = nullptr;
        QTRY_VERIFY((question = dialog()->findChild<QObject *>(QStringLiteral("exportReplaceQuestion"))) &&
                    question->property("visible").toBool());
        QVERIFY(QMetaObject::invokeMethod(question, "answer", Q_ARG(QVariant, QStringLiteral("cancel"))));
        QCOMPARE(contents(out), QByteArray("keep me"));
        QVERIFY(!dialog()->property("reported").toBool());
        run();
        QTRY_VERIFY(question->property("visible").toBool());
        QVERIFY(QMetaObject::invokeMethod(question, "answer", Q_ARG(QVariant, QStringLiteral("replace"))));
        QTRY_VERIFY(dialog()->property("reported").toBool());
        QCOMPARE(contents(out), QByteArray("first\nsecond\nthird\n"));
    }

    void onlyTheSelectedLines()
    {
        QVERIFY(!open("selected.ass").isEmpty());
        const auto lines = session()->document().lines();
        session()->setSelection(application::Selection{lines[2]->id, {lines[2]->id}, lines[2]->id, {}});
        application->editor().reloadFromSession();
        openDialog();
        const QString out = dir.filePath(QStringLiteral("selected.txt"));
        choose("text", out);
        part("exportLines")->setProperty("currentIndex", 1);
        run();
        QTRY_VERIFY(dialog()->property("reported").toBool());
        QCOMPARE(contents(out), QByteArray("second\n"));
    }

    void theChoiceIsRememberedPerDocument()
    {
        QVERIFY(!open("remembered.ass").isEmpty());
        openDialog();
        choose("microdvd", dir.filePath(QStringLiteral("remembered.sub")));
        part("exportFps")->setProperty("text", QStringLiteral("25"));
        part<QObject>("exportMerge")->setProperty("checked", true);
        run();
        QTRY_VERIFY(dialog()->property("reported").toBool());
        QCOMPARE(contents(dir.filePath(QStringLiteral("remembered.sub"))),
                 QByteArray("{25}{50}{y:i}first\r\n{50}{75}second\r\n{75}{100}third\r\n"));
        QVERIFY(QMetaObject::invokeMethod(part("exportClose"), "click"));
        QTRY_VERIFY(!dialog()->property("visible").toBool());

        QVERIFY(!open("other.ass").isEmpty());
        openDialog();
        choose("sbv", dir.filePath(QStringLiteral("other.sbv")));
        run();
        QTRY_VERIFY(dialog()->property("reported").toBool());
        QVERIFY(QMetaObject::invokeMethod(part("exportClose"), "click"));

        const QString remembered = dir.filePath(QStringLiteral("remembered.ass"));
        QVERIFY(targets(remembered));
        openDialog();
        QCOMPARE(dialog()->property("format").toString(), QStringLiteral("microdvd"));
        QCOMPARE(part("exportFps")->property("text").toString(), QStringLiteral("25"));
        QVERIFY(part<QObject>("exportMerge")->property("checked").toBool());
        QVERIFY(!part("exportClose")->isVisible());
        QVERIFY(QMetaObject::invokeMethod(part("exportCancel"), "click"));

        QVERIFY(!open("new.ass").isEmpty());
        openDialog();
        QCOMPARE(dialog()->property("format").toString(), QStringLiteral("sbv"));
        QCOMPARE(part("exportDestination")->property("text").toString(), dir.filePath(QStringLiteral("new.sbv")));
    }

    void aTextExportTakesAnEncodingAndAsksAboutWhatItCannotHold()
    {
        QVERIFY(!open("encoded.ass",
                      "[Script Info]\nScriptType: v4.00+\n\n[Events]\n"
                      "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                      "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,日本語\n"
                      "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,café ☃\n")
                     .isEmpty());
        openDialog();
        const QString out = dir.filePath(QStringLiteral("encoded.txt"));
        choose("vtt", out);
        QVERIFY(!part("exportEncoding")->isVisible());
        choose("text", out);
        QTRY_VERIFY(part("exportEncoding")->isVisible());
        const QVariantList encodings = part("exportEncoding")->property("model").toList();
        QCOMPARE(encodings.size(), 17);
        QCOMPARE(encodings.first().toMap().value(QStringLiteral("name")).toString(), QStringLiteral("UTF-8"));
        QCOMPARE(part("exportEncoding")->property("currentIndex").toInt(), 0);
        int shiftJis = -1;
        for (int i = 0; i < encodings.size(); ++i)
            if (encodings[i].toMap().value(QStringLiteral("name")).toString() == QLatin1String("Shift_JIS"))
                shiftJis = i;
        QVERIFY(shiftJis > 0);
        part("exportEncoding")->setProperty("currentIndex", shiftJis);
        run();
        QObject *question = nullptr;
        QTRY_VERIFY((question = dialog()->findChild<QObject *>(QStringLiteral("exportReplaceQuestion"))) &&
                    question->property("visible").toBool());
        QVERIFY(question->property("detail").toString().endsWith(QStringLiteral(": é ☃")));
        QVERIFY(QMetaObject::invokeMethod(question, "answer", Q_ARG(QVariant, QStringLiteral("cancel"))));
        QVERIFY(!QFile::exists(out));
        run();
        QTRY_VERIFY(question->property("visible").toBool());
        QVERIFY(QMetaObject::invokeMethod(question, "answer", Q_ARG(QVariant, QStringLiteral("write"))));
        QTRY_VERIFY(dialog()->property("reported").toBool());
        QVERIFY(contents(out).startsWith(QByteArray("\x93\xfa\x96\x7b\x8c\xea\n" "caf")));
        QVERIFY(QMetaObject::invokeMethod(part("exportClose"), "click"));
        QTRY_VERIFY(!dialog()->property("visible").toBool());

        openDialog();
        QCOMPARE(part("exportEncoding")->property("currentIndex").toInt(), shiftJis);
    }

    void aFrameRateIsNeededForMicroDvd()
    {
        QVERIFY(!open("fps.ass").isEmpty());
        openDialog();
        choose("microdvd", dir.filePath(QStringLiteral("fps.sub")));
        part("exportFps")->setProperty("text", QStringLiteral("0"));
        QVERIFY(!part("exportRun")->property("enabled").toBool());
        choose("srt", dir.filePath(QStringLiteral("fps.srt")));
        QVERIFY(part("exportRun")->property("enabled").toBool());
    }

    void ttmlTakesALanguageFramesAndTheNetflixStyle()
    {
        QVERIFY(!open("timed.ass").isEmpty());
        openDialog();
        const QString out = dir.filePath(QStringLiteral("timed.ttml"));
        choose("ttml", out);
        QVERIFY(part("exportTtmlNetflix")->isVisible());
        QVERIFY(part("exportTtmlFrames")->isVisible());
        QVERIFY(part("exportLanguage")->isVisible());
        QVERIFY(!part("exportFps")->isVisible());
        QVERIFY(!part("exportMerge")->isVisible());

        part("exportLanguage")->setProperty("text", QStringLiteral("pt BR"));
        run();
        QTRY_VERIFY(part("exportProblem")->isVisible());
        QCOMPARE(part("exportProblem")->property("text").toString(),
                 QStringLiteral("Enter a language code such as en or pt-BR, or leave it empty."));
        QVERIFY(!QFile::exists(out));

        part("exportLanguage")->setProperty("text", QStringLiteral("pt-BR"));
        part<QObject>("exportTtmlFrames")->setProperty("checked", true);
        QTRY_VERIFY(part("exportFps")->isVisible());
        part("exportFps")->setProperty("text", QStringLiteral("25"));
        run();
        QTRY_VERIFY(dialog()->property("reported").toBool());
        const QByteArray ttml = contents(out);
        QVERIFY(ttml.contains("xml:lang=\"pt-BR\" ttp:profile=\"http://www.w3.org/ns/ttml/profile/imsc1/text\" "
                              "ttp:frameRate=\"25\">"));
        QVERIFY(ttml.contains("<p begin=\"25f\" end=\"50f\" region=\"bottom\" style=\"Default\" "
                              "tts:textAlign=\"center\"><span tts:fontStyle=\"italic\">first</span></p>"));
        QVERIFY(QMetaObject::invokeMethod(part("exportClose"), "click"));
        QTRY_VERIFY(!dialog()->property("visible").toBool());

        openDialog();
        QCOMPARE(dialog()->property("format").toString(), QStringLiteral("ttml"));
        QCOMPARE(part("exportLanguage")->property("text").toString(), QStringLiteral("pt-BR"));
        QVERIFY(part<QObject>("exportTtmlFrames")->property("checked").toBool());
        QCOMPARE(part("exportFps")->property("text").toString(), QStringLiteral("25"));

        part<QObject>("exportTtmlNetflix")->setProperty("checked", true);
        part<QObject>("exportTtmlFrames")->setProperty("checked", false);
        QTRY_VERIFY(!part("exportTtmlFrames")->isVisible());
        QVERIFY(part("exportFps")->isVisible());
        const QString dfxp = dir.filePath(QStringLiteral("timed.dfxp"));
        choose("dfxp", dfxp);
        run();
        QTRY_VERIFY(dialog()->property("reported").toBool());
        const QByteArray netflix = contents(dfxp);
        QVERIFY(!netflix.contains("ttp:profile"));
        QVERIFY(netflix.contains("ttp:frameRate=\"25\">"));
        QVERIFY(!netflix.contains("tts:color"));
        const QVariantList notes = dialog()->property("report").toMap().value(QStringLiteral("notes")).toList();
        QCOMPARE(notes.size(), 2);
        QCOMPARE(notes[0].toMap().value(QStringLiteral("losses")).toString(), QStringLiteral("Clip removed"));
    }

    void srv3IsYtSubConvertersConversionWithItsDropsReported()
    {
        const QString source = open("youtube.ass");
        QVERIFY(!source.isEmpty());
        const auto revision = session()->revision();
        openDialog();
        const QString out = dir.filePath(QStringLiteral("youtube.ytt"));
        choose("srv3", out);
        QVERIFY(part("exportSrv3Hint")->isVisible());
        QVERIFY(!part("exportMerge")->isVisible());
        QQuickItem *presetName = nullptr;
        QTRY_VERIFY((presetName = findVisual(part("exportSrv3Hint")->window()->contentItem(), QStringLiteral("srv3PresetName"))));
        QTRY_VERIFY(!presetName->property("truncated").toBool());
        run();
        QTRY_VERIFY(dialog()->property("reported").toBool());
        const auto expected = core::exportDocument(session()->document(), core::ExportFormat::Srv3, {}).bytes;
        QCOMPARE(contents(out), QByteArray(reinterpret_cast<const char *>(expected.data()), qsizetype(expected.size())));
        QVERIFY(contents(out).startsWith("\xEF\xBB\xBF<?xml version=\"1.0\" encoding=\"utf-8\"?><timedtext format=\"3\">"));
        QCOMPARE(part("exportSummary")->property("text").toString(), QStringLiteral("Saved. 2 lines lost something srv3 can’t carry."));
        const QVariantList notes = dialog()->property("report").toMap().value(QStringLiteral("notes")).toList();
        QCOMPARE(notes.size(), 2);
        QCOMPARE(notes[0].toMap().value(QStringLiteral("losses")).toString(), QStringLiteral("Clip removed"));
        QCOMPARE(notes[1].toMap().value(QStringLiteral("losses")).toString(), QStringLiteral("Rotation or shearing removed"));
        QCOMPARE(session()->revision(), revision);
        QCOMPARE(contents(source), QByteArray(kSubtitles));
    }

    QQuickItem *srv3Row(int index) const
    {
        return findVisual(dialog()->property("contentItem").value<QQuickItem *>(), QStringLiteral("exportSrv3Row%1").arg(index));
    }
    QQuickItem *inRow(int index, const QString &name) const
    {
        QQuickItem *row = srv3Row(index);
        return row ? findVisual(row, name) : nullptr;
    }
    QString srv3Key() const
    {
        const auto value = session()->document().scriptInfo(u8"Hikari srv3 1");
        return value ? QString::fromUtf8(reinterpret_cast<const char *>(value->data()), qsizetype(value->size())) : QString();
    }

    void srv3StyleOptionsAreSavedOnExportAsOneUndoStep()
    {
        QVERIFY(!open("options.ass", kYouTube).isEmpty());
        openDialog();
        choose("srv3", dir.filePath(QStringLiteral("options.ytt")));
        QTRY_VERIFY(part("exportSrv3Styles")->isVisible());
        QVERIFY(srv3Row(0)->isVisible());
        QVERIFY(!srv3Row(1)->isVisible());
        QVERIFY(srv3Row(2)->isVisible());
        QVERIFY(part("exportSrv3All")->isVisible());
        part<QObject>("exportSrv3All")->setProperty("checked", true);
        QTRY_VERIFY(srv3Row(1)->isVisible());
        QVERIFY(!inRow(1, QStringLiteral("exportSrv3Shadow1"))->isEnabled());
        QVERIFY(inRow(2, QStringLiteral("exportSrv3Shadow1"))->property("checked").toBool());
        QVERIFY(inRow(0, QStringLiteral("exportSrv3Shadow4"))->property("checked").toBool());
        QVERIFY(!inRow(0, QStringLiteral("exportSrv3Colour_text"))->isEnabled());
        QVERIFY(!inRow(0, QStringLiteral("exportSrv3Reset"))->isEnabled());

        QVERIFY(QMetaObject::invokeMethod(inRow(0, QStringLiteral("exportSrv3Shadow2")), "toggle"));
        QVERIFY(QMetaObject::invokeMethod(inRow(0, QStringLiteral("exportSrv3Shadow2")), "toggled"));
        QVERIFY(QMetaObject::invokeMethod(inRow(0, QStringLiteral("exportSrv3Karaoke")), "toggle"));
        QVERIFY(QMetaObject::invokeMethod(inRow(0, QStringLiteral("exportSrv3Karaoke")), "toggled"));
        QTRY_VERIFY(inRow(0, QStringLiteral("exportSrv3Colour_text"))->isEnabled());
        QVERIFY(inRow(0, QStringLiteral("exportSrv3Reset"))->isEnabled());
        QVERIFY(QMetaObject::invokeMethod(inRow(0, QStringLiteral("exportSrv3Colour_text")), "click"));
        auto *popover = dialog()->findChild<QObject *>(QStringLiteral("exportSrv3ColourPopover"));
        QTRY_VERIFY(popover && popover->property("opened").toBool());
        QVERIFY(!popover->property("hasAlpha").toBool());
        QVERIFY(popover->property("canClear").toBool());
        QVERIFY(QMetaObject::invokeMethod(popover, "setHex", Q_ARG(QVariant, QStringLiteral("#FFE45C"))));
        QVERIFY(QMetaObject::invokeMethod(popover, "accept"));
        QTRY_VERIFY(!popover->property("opened").toBool());
        QVERIFY(QMetaObject::invokeMethod(inRow(0, QStringLiteral("exportSrv3Colour_outline")), "click"));
        QTRY_VERIFY(popover->property("opened").toBool());
        QVERIFY(QMetaObject::invokeMethod(popover, "clear"));
        QTRY_VERIFY(!popover->property("opened").toBool());

        const auto revision = session()->revision();
        const auto steps = session()->historySize();
        run();
        QTRY_VERIFY(dialog()->property("reported").toBool());
        QCOMPARE(srv3Key(), QStringLiteral("Default,soft+hard,karaoke,#FFE45C,,"));
        QCOMPARE(session()->historySize(), steps + 1);
        QVERIFY(session()->revision() != revision);
        QCOMPARE(part("exportSrv3Saved")->property("text").toString(), QStringLiteral("Style options for 1 style saved in the subtitle file."));
        const auto expected = core::exportDocument(session()->document(), core::ExportFormat::Srv3, {}).bytes;
        QCOMPARE(contents(dir.filePath(QStringLiteral("options.ytt"))),
                 QByteArray(reinterpret_cast<const char *>(expected.data()), qsizetype(expected.size())));
        QVERIFY(QMetaObject::invokeMethod(part("exportClose"), "click"));
        QTRY_VERIFY(!dialog()->property("visible").toBool());

        openDialog();
        QTRY_VERIFY(inRow(0, QStringLiteral("exportSrv3Shadow2"))->property("checked").toBool());
        QVERIFY(inRow(0, QStringLiteral("exportSrv3Reset"))->isEnabled());
        QVERIFY(QMetaObject::invokeMethod(inRow(0, QStringLiteral("exportSrv3Reset")), "click"));
        QTRY_VERIFY(!inRow(0, QStringLiteral("exportSrv3Shadow2"))->property("checked").toBool());
        part("exportDestination")->setProperty("text", dir.filePath(QStringLiteral("reset.ytt")));
        run();
        QTRY_VERIFY(dialog()->property("reported").toBool());
        QCOMPARE(srv3Key(), QString());
        QVERIFY(QMetaObject::invokeMethod(part("exportClose"), "click"));
        QTRY_VERIFY(!dialog()->property("visible").toBool());

        QVERIFY(session()->undo());
        QCOMPARE(srv3Key(), QStringLiteral("Default,soft+hard,karaoke,#FFE45C,,"));
    }

    void srv3OptionsAreDroppedOnCancel()
    {
        QVERIFY(!open("cancel.ass", kYouTube).isEmpty());
        const auto steps = session()->historySize();
        openDialog();
        choose("srv3", dir.filePath(QStringLiteral("cancel.ytt")));
        QTRY_VERIFY(inRow(0, QStringLiteral("exportSrv3Karaoke")));
        QVERIFY(QMetaObject::invokeMethod(inRow(0, QStringLiteral("exportSrv3Karaoke")), "toggle"));
        QVERIFY(QMetaObject::invokeMethod(inRow(0, QStringLiteral("exportSrv3Karaoke")), "toggled"));
        QVERIFY(QMetaObject::invokeMethod(dialog(), "close"));
        QTRY_VERIFY(!dialog()->property("visible").toBool());
        QCOMPARE(session()->historySize(), steps);
        QCOMPARE(srv3Key(), QString());
        openDialog();
        choose("srv3", dir.filePath(QStringLiteral("cancel.ytt")));
        QTRY_VERIFY(inRow(0, QStringLiteral("exportSrv3Karaoke")));
        QVERIFY(!inRow(0, QStringLiteral("exportSrv3Karaoke"))->property("checked").toBool());
    }

    void aRelativePathIsRefused()
    {
        QVERIFY(!open("relative.ass").isEmpty());
        openDialog();
        choose("srt", QStringLiteral("relative.srt"));
        run();
        QTRY_VERIFY(part("exportProblem")->isVisible());
        QVERIFY(!dialog()->property("reported").toBool());
    }

    void aWriteThatFailsOffersAnotherFolder()
    {
        QVERIFY(!open("unwritable.ass").isEmpty());
        openDialog();
        const QString out = dir.filePath(QStringLiteral("no-such-folder/unwritable.srt"));
        choose("srt", out);
        run();
        QTRY_VERIFY(part("exportWriteFailed")->isVisible());
        QVERIFY(!part("exportProblem")->isVisible());
        QVERIFY(part("exportWriteFailedText")->property("text").toString().startsWith(QStringLiteral("Couldn’t write unwritable.srt: ")));
        QVERIFY(dialog()->property("problemDetails").toString().startsWith(QDir::toNativeSeparators(out) + u'\n'));
        QVERIFY(part("exportChooseFolder")->isVisible());
        QVERIFY(part("exportRun")->isVisible());
        QVERIFY(!dialog()->property("reported").toBool());
    }

    void reopeningAfterAReportAndAThemeChangePutsTheFormBackAtTheTop()
    {
        QVERIFY(!open("episode.ass").isEmpty());
        openDialog();
        auto *window = qobject_cast<QQuickWindow *>(dialog());
        QVERIFY(window);
        const auto formTop = [&] { return part("exportFormat")->mapToScene({0, 0}).y(); };
        QVERIFY(QTest::qWaitForWindowExposed(window));
        const qreal top = formTop();
        const int height = window->height();
        choose("srt", dir.filePath(QStringLiteral("episode.srt")));
        run();
        QTRY_VERIFY(dialog()->property("reported").toBool());
        QTRY_VERIFY(window->height() > height);
        QVERIFY(QMetaObject::invokeMethod(dialog(), "close"));
        QTRY_VERIFY(!window->isVisible());
        auto &settings = *application->settingsStore();
        const QVariant theme = settings.value(QStringLiteral("appearance.theme"));
        const QVariant followSystem = settings.value(QStringLiteral("appearance.followSystem"));
        auto restore = qScopeGuard([&] {
            settings.setValue(QStringLiteral("appearance.theme"), theme);
            settings.setValue(QStringLiteral("appearance.followSystem"), followSystem);
        });
        settings.setValue(QStringLiteral("appearance.followSystem"), false);
        settings.setValue(QStringLiteral("appearance.theme"), QStringLiteral("highContrastBlack"));
        openDialog();
        QTRY_COMPARE(window->height(), height);
        QTRY_COMPARE(formTop(), top);
    }

    void nothingLostIsOneSuccessLine()
    {
        QVERIFY(!open("plain.ass", kPlain).isEmpty());
        openDialog();
        choose("srt", dir.filePath(QStringLiteral("plain.srt")));
        const auto footerGap = [&] {
            const QRectF exportRect = part("exportRun")->mapRectToScene(part("exportRun")->boundingRect());
            const QRectF cancelRect = part("exportCancel")->mapRectToScene(part("exportCancel")->boundingRect());
            return std::max(cancelRect.left() - exportRect.right(), exportRect.left() - cancelRect.right());
        };
        QTRY_VERIFY2(footerGap() > 0 && footerGap() <= 12, qPrintable(QString::number(footerGap())));
        run();
        QTRY_VERIFY(dialog()->property("reported").toBool());
        QVERIFY(part("exportNothingLost")->isVisible());
        QVERIFY(!part("exportLostPanel")->isVisible());
        QCOMPARE(part("exportNothingLostText")->property("text").toString(),
                 QStringLiteral("Saved plain.srt · 3 lines · nothing lost"));
        QCOMPARE(part("exportNothingLost")->height(), 30.0);
        QVERIFY(part("exportShowFile")->isVisible());
        QVERIFY(!part("exportRun")->isVisible());
        QVERIFY(QString::fromLatin1(part<QObject>("exportClose")->metaObject()->className()).startsWith(QLatin1String("PrimaryButton")));
        QVERIFY(!part("exportCancel")->isVisible());
    }

    void beforeExportStartsWithNoStepsAndRunsTheOnesTurnedOn()
    {
        QVERIFY(!open("episode.ass").isEmpty());
        openDialog();
        QVERIFY(steps()->property("visible").toBool());
        QVERIFY(part("beforeExportNone")->isVisible());
        QCOMPARE(part("beforeExportRecipe")->property("text").toString(), QStringLiteral("No steps"));
        addStep(QStringLiteral("transform-frame-rate"), transformTo(50));
        QTRY_VERIFY(part("beforeExportSteps")->isVisible());
        QCOMPARE(part("beforeExportShowSteps")->property("text").toString(), QStringLiteral("Hide steps"));
        const QString out = dir.filePath(QStringLiteral("transformed.srt"));
        choose("srt", out);
        run();
        QTRY_VERIFY(dialog()->property("reported").toBool());
        QVERIFY2(contents(out).contains("00:00:02,000 --> 00:00:04,000"), contents(out).constData());
        QCOMPARE(part("exportRanBefore")->property("text").toString(), QStringLiteral("Ran before export: Transform frame rate."));
        QCOMPARE(contents(dir.filePath(QStringLiteral("episode.ass"))), QByteArray(kSubtitles));
    }

    void aFailingStepWritesNothingAndCanBeTurnedOff()
    {
        QVERIFY(!open("episode.ass").isEmpty());
        openDialog();
        addStep(QStringLiteral("transform-frame-rate"), transformTo(0));
        const QString out = dir.filePath(QStringLiteral("failing.srt"));
        choose("srt", out);
        run();
        QTRY_VERIFY(part("beforeExportFailure")->isVisible());
        QVERIFY(!dialog()->property("reported").toBool());
        QVERIFY(!QFile::exists(out));
        QCOMPARE(part("beforeExportFailureTitle")->property("text").toString(),
                 QStringLiteral("Not saved. “Transform frame rate” failed."));
        QVERIFY(QMetaObject::invokeMethod(part("beforeExportTurnOff"), "click"));
        QTRY_VERIFY(dialog()->property("reported").toBool());
        QVERIFY2(contents(out).contains("00:00:01,000 --> 00:00:02,000"), contents(out).constData());
        QVERIFY(part("exportRanBefore")->property("text").toString().isEmpty());
    }

    void aSavedRecipeComesBackWithItsStepsAndOrder()
    {
        QVERIFY(!open("episode.ass").isEmpty());
        openDialog();
        addStep(QStringLiteral("fix-styles"));
        QVERIFY(QMetaObject::invokeMethod(steps(), "move", Q_ARG(QVariant, 3), Q_ARG(QVariant, 0)));
        const QVariantList made = steps()->property("steps").toList();
        QCOMPARE(made.value(0).toMap().value(QStringLiteral("id")).toString(), QStringLiteral("fix-styles"));
        QVERIFY(QMetaObject::invokeMethod(steps(), "saveRecipe", Q_ARG(QVariant, QStringLiteral(" Release ")),
                                          Q_ARG(QVariant, QStringLiteral("mine"))));
        QCOMPARE(steps()->property("recipe").toString(), QStringLiteral("Release"));
        QVERIFY(!steps()->property("changed").toBool());
        QVERIFY(QMetaObject::invokeMethod(steps(), "setOn", Q_ARG(QVariant, 0), Q_ARG(QVariant, false)));
        QVERIFY(steps()->property("changed").toBool());
        QTRY_VERIFY(part("beforeExportChanged")->isVisible());

        QVERIFY(QMetaObject::invokeMethod(steps(), "chooseNone"));
        QVERIFY(QMetaObject::invokeMethod(steps(), "chooseRecipe", Q_ARG(QVariant, QStringLiteral("Release")),
                                          Q_ARG(QVariant, QStringLiteral("mine"))));
        QCOMPARE(steps()->property("steps").toList(), made);
        QCOMPARE(part("beforeExportRecipe")->property("text").toString(), QStringLiteral("Release"));
        QVERIFY(application->settingsStore()->list("export.recipes").value(0).contains(QStringLiteral("\"fix-styles\"")));
    }

    void aLuaStepWhoseScriptIsntLoadedStaysOffAndIsCounted()
    {
        QVERIFY(!open("episode.ass").isEmpty());
        QVERIFY(application->saveExportRecipe(
            QStringLiteral("Signs"), QStringLiteral("mine"),
            QVariantList{QVariantMap{{QStringLiteral("id"), QStringLiteral("lua:sign-fx.lua/Sign blur pass")},
                                     {QStringLiteral("on"), true}}}));
        openDialog();
        QVERIFY(QMetaObject::invokeMethod(steps(), "chooseRecipe", Q_ARG(QVariant, QStringLiteral("Signs")),
                                          Q_ARG(QVariant, QStringLiteral("mine"))));
        QVERIFY(!steps()->property("steps").toList().value(0).toMap().value(QStringLiteral("on")).toBool());
        QTRY_VERIFY(part("beforeExportMissing")->isVisible());
        QCOMPARE(part("beforeExportMissing")->property("text").toString(),
                 QStringLiteral("1 step won’t run: its script isn’t loaded."));
        QVERIFY(part("exportRun")->property("enabled").toBool());
    }
};

QTEST_MAIN(ExportDialogTest)
#include "export_dialog_tests.moc"
