#include "theme.h"
#include "whats_new_content.h"

#include <QAccessible>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QGuiApplication>
#include <QImage>
#include <QImageReader>
#include <QPalette>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QRegularExpression>
#include <QQuickItem>
#include <QQuickWindow>
#include <QScopeGuard>
#include <QTemporaryDir>
#include <QTranslator>
#include <QtQml/qqmlextensionplugin.h>
#include <QtQuickTest/quicktest.h>
#include <QtTest>

#include <algorithm>
#include <memory>

Q_IMPORT_QML_PLUGIN(Hikari_UiPlugin)

using hikari::ui::WhatsNewContent;
namespace theme = hikari::ui::theme;

namespace {

const QByteArray kQml = R"(
import QtQuick
import Hikari.Ui
Window {
    id: window
    width: 1366; height: 768
    property alias home: home
    property alias app: app
    property alias offer: offer
    property alias keys: keys
    QtObject {
        id: keys
        property var keys: ({ GLOBAL_QUICK_OPEN: "Ctrl-P", GLOBAL_ADD_PAGE: "Ctrl-T", GLOBAL_OPEN_SUBS: "Ctrl-O",
                              GLOBAL_OPEN_VIDEO: "Ctrl-Shift-O" })
        function accelOf(command, window) { return keys.keys[command] ?? "" }
    }
    QtObject {
        id: app
        signal recentChanged()
        signal recentProjectsChanged()
        signal projectsChanged()
        signal sessionRestored()
        signal filesForwarded()
        property bool home: true
        property int sessionRestore: 0
        property var recentRows: []
        property var projectRows: []
        property var session: []
        property string project: ""
        property var tabs: []
        property var removed: []
        property QtObject settings: QtObject {
            signal changed(string id)
            property var values: ({ "home.recentTab": "files", "plugins.checkUpdates": true, "ai.off": false,
                                    "new.styleCatalog": "" })
            function value(id) { return values[id] }
            function setValue(id, v) { values[id] = v; changed(id) }
        }
        property QtObject pluginManager: QtObject {
            property bool available: true
            property var plugins: []
        }
        property QtObject pluginMarketplace: QtObject {
            property bool available: true
            property int updates: 0
            property int updateAllCalls: 0
            function updateAll() { ++updateAllCalls }
        }
        function homeRecent() { return recentRows }
        function homeRecentProjects() { return projectRows }
        function lastSessionSummary() { return { names: session } }
        function projectName(w) { return project }
        function projectLastTabs(w) { return { names: tabs } }
        function removeRecent(path) { removed = removed.concat([path]) }
        function removeRecentProject(path) { removed = removed.concat([path]) }
        function removeMissingRecent() {}
        function removeMissingRecentProjects() {}
        function showInFolder(path) {}
        function copyText(text) {}
        function reopenProjectTabs(w) {}
        function startupOffer() { return "" }
        function startupOfferNames() { return [] }
        function recoveryBundles() { return [] }
        function startedWithPaths() { return false }
    }
    StartupOffer {
        id: offer
        app: app
    }
    HomePage {
        id: home
        objectName: "homePage"
        anchors.fill: parent
        app: app
        offer: offer
        version: "0.1.0-beta.6"
    }
    Component.onCompleted: MenuKeys.hotkeys = keys
}
)";

const QByteArray kCardQml = R"(
import QtQuick
import QtQuick.Layouts
import Hikari.Ui
Window {
    width: 400; height: 480
    HomeCard {
        objectName: "card"
        width: 300; height: 120
        Text {
            objectName: "words"
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: "Styles, fonts and timing all live in one window. Open a script, pick a style, nudge a line and play it back; "
                  + "the preview follows every change while the video keeps its place. Collect fonts gathers what a release "
                  + "needs, and the checks flag lines that overlap, run too fast or leave the screen."
        }
    }
}
)";

QQuickItem *findItem(QQuickItem *root, const QString &name)
{
    if (root->objectName() == name)
        return root;
    for (QQuickItem *child : root->childItems())
        if (QQuickItem *found = findItem(child, name))
            return found;
    return nullptr;
}

QVariantMap recentRow(const QString &name, const QString &path, bool missing = false)
{
    return {{QStringLiteral("name"), name},
            {QStringLiteral("path"), path},
            {QStringLiteral("missing"), missing},
            {QStringLiteral("opened"), QDateTime::currentDateTime()}};
}

QVariantMap plugin(const QString &name, bool enabled, const QString &held = {})
{
    return {{QStringLiteral("id"), QStringLiteral("com.example.") + name.toLower()},
            {QStringLiteral("name"), name},
            {QStringLiteral("enabled"), enabled},
            {QStringLiteral("held"), held}};
}

void writeText(const QString &path, const QByteArray &text)
{
    QFile file(path);
    QVERIFY(file.open(QIODevice::WriteOnly));
    file.write(text);
}

}

class HomePageTests : public QObject {
    Q_OBJECT

    QTranslator english;
    std::unique_ptr<QQmlEngine> engine;
    std::unique_ptr<QQuickWindow> window;
    QQuickItem *home = nullptr;
    QObject *app = nullptr;
    QObject *offer = nullptr;

    QQuickItem *item(const char *name) const { return findItem(home, QLatin1String(name)); }
    QObject *settings() const { return app->property("settings").value<QObject *>(); }
    QVariant setting(const char *id) const
    {
        QVariant value;
        QMetaObject::invokeMethod(settings(), "value", Q_RETURN_ARG(QVariant, value), Q_ARG(QVariant, QString::fromLatin1(id)));
        return value;
    }
    void setSetting(const char *id, const QVariant &value)
    {
        QVERIFY(QMetaObject::invokeMethod(settings(), "setValue", Q_ARG(QVariant, QString::fromLatin1(id)), Q_ARG(QVariant, value)));
    }
    void reload() { QVERIFY(QMetaObject::invokeMethod(home, "reload")); }
    void settle() const { QQuickTest::qWaitForPolish(window.get()); }
    bool shown(const char *name) const
    {
        settle();
        QQuickItem *found = item(name);
        return found && found->isVisible() && found->width() > 0 && found->height() > 0;
    }
    QRectF inHome(QQuickItem *control) const
    {
        settle();
        return control->mapRectToItem(home, QRectF(0, 0, control->width(), control->height()));
    }
    QRectF inHome(const char *name) const { return inHome(item(name)); }
    QString text(const char *name) const { return item(name)->property("text").toString(); }
    QString accessibleName(QQuickItem *control) const
    {
        QAccessibleInterface *face = QAccessible::queryAccessibleInterface(control);
        return face ? face->text(QAccessible::Name) : QString();
    }

    void showAt(QSize size)
    {
        window->resize(size);
        QVERIFY(QTest::qWaitForWindowExposed(window.get()));
        QVERIFY(QQuickTest::qWaitForPolish(window.get()));
    }

    void fillRecent(int count)
    {
        QVariantList rows;
        for (int i = 0; i < count; ++i)
            rows << recentRow(QStringLiteral("Episode %1.ass").arg(i + 1, 2, 10, QLatin1Char('0')),
                              QStringLiteral("/shows/sprite/Episode %1.ass").arg(i + 1, 2, 10, QLatin1Char('0')));
        app->setProperty("recentRows", rows);
        reload();
    }

    void shoot(const QString &name)
    {
        const QString out = qEnvironmentVariable("HIKARI_SURFACE_SHOT_DIR");
        if (out.isEmpty())
            return;
        QVERIFY(QDir().mkpath(out));
        auto restore = qScopeGuard([] {
            theme::endPreview();
            QGuiApplication::setPalette(QPalette());
        });
        for (const auto code : theme::kCodes) {
            theme::preview({{QStringLiteral("appearance.theme"), theme::codeName(code)},
                            {QStringLiteral("appearance.followSystem"), false}});
            QGuiApplication::setPalette(theme::palette(theme::current().roles));
            QQuickTest::qWaitForPolish(window.get());
            QTest::qWait(100);
            QVERIFY(window->grabWindow().save(out + QLatin1Char('/') + name + QLatin1Char('-') + QString::number(window->width())
                                              + QLatin1Char('x') + QString::number(window->height()) + QLatin1Char('-')
                                              + theme::codeName(code) + QStringLiteral(".png")));
        }
    }

private slots:
    void initTestCase()
    {
        QVERIFY(english.load(QStringLiteral(HIKARI_EN_CATALOG)));
        QCoreApplication::installTranslator(&english);
    }
    void cleanupTestCase() { QCoreApplication::removeTranslator(&english); }

    void init()
    {
        QTest::failOnWarning(QRegularExpression(QStringLiteral("Binding loop")));
        engine = std::make_unique<QQmlEngine>();
        QQmlComponent component(engine.get());
        component.setData(kQml, QUrl(QStringLiteral("qrc:/home-page-test.qml")));
        QVERIFY2(component.isReady(), qPrintable(component.errorString()));
        window.reset(qobject_cast<QQuickWindow *>(component.create()));
        QVERIFY(window);
        home = window->property("home").value<QQuickItem *>();
        app = window->property("app").value<QObject *>();
        offer = window->property("offer").value<QObject *>();
        window->show();
        QVERIFY(QTest::qWaitForWindowExposed(window.get()));
    }
    void cleanup()
    {
        window.reset();
        engine.reset();
    }

    void theBuiltInContentIsBeta6sFourItems()
    {
        WhatsNewContent content;
        content.setVersion(QStringLiteral("0.1.0-beta.6"));
        QCOMPARE(content.items().size(), 4);
        QVERIFY(!content.caption().isEmpty());
        QCOMPARE(content.credit(), QStringLiteral("Sprite Fright © Blender Foundation | studio.blender.org, CC BY 4.0"));
        QCOMPARE(content.picture(), QUrl(QStringLiteral("qrc:/hikari/ui/whats-new/0.1.0-beta.6.jpg")));
        const QImage picture(QStringLiteral(":/hikari/ui/whats-new/0.1.0-beta.6.jpg"));
        QCOMPARE(picture.size(), QSize(600, 216));
        for (const QVariant &entry : content.items()) {
            const QVariantMap item = entry.toMap();
            QVERIFY(QFile::exists(QStringLiteral(":/qt/qml/Hikari/Ui/icons/") + item.value(QStringLiteral("icon")).toString() + QStringLiteral(".svg")));
            QVERIFY(!item.value(QStringLiteral("name")).toString().isEmpty());
            QVERIFY(item.value(QStringLiteral("text")).toString().endsWith(QLatin1Char('.')));
        }
    }

    void everyContentFileIsExtractedForTranslation()
    {
        QCOMPARE(WhatsNewContent::untranslatedTexts(QStringLiteral(HIKARI_WHATS_NEW_DIR)), QStringList());
        QVERIFY(!WhatsNewContent::sourceTexts(QStringLiteral(HIKARI_WHATS_NEW_DIR)).isEmpty());
    }

    void aLanguageSwitchTranslatesTheShownContent()
    {
        struct Marked : QTranslator {
            bool isEmpty() const override { return false; }
            QString translate(const char *context, const char *source, const char *, int) const override
            {
                return qstrcmp(context, "HikariSub.WhatsNew") == 0 ? QStringLiteral("[%1]").arg(QString::fromUtf8(source)) : QString();
            }
        } marked;
        WhatsNewContent content;
        content.setVersion(QStringLiteral("0.1.0-beta.6"));
        const QString caption = content.caption();
        QSignalSpy changed(&content, &WhatsNewContent::changed);
        QVERIFY(QCoreApplication::installTranslator(&marked));
        const auto removed = qScopeGuard([&marked] { QCoreApplication::removeTranslator(&marked); });
        QVERIFY(!changed.isEmpty());
        QCOMPARE(content.caption(), QStringLiteral("[%1]").arg(caption));
        const QVariantMap first = content.items().constFirst().toMap();
        QVERIFY(first.value(QStringLiteral("name")).toString().startsWith(QLatin1Char('[')));
        QVERIFY(first.value(QStringLiteral("text")).toString().startsWith(QLatin1Char('[')));
    }

    void everyPictureIsAJpegOfTheRightSize()
    {
        const QDir folder(QStringLiteral(HIKARI_WHATS_NEW_DIR));
        const QFileInfoList tomls = folder.entryInfoList({QStringLiteral("*.toml")}, QDir::Files);
        QVERIFY(!tomls.isEmpty());
        for (const QFileInfo &toml : tomls) {
            const QFileInfo picture(folder.filePath(toml.completeBaseName() + QStringLiteral(".jpg")));
            QVERIFY2(picture.exists(), qPrintable(picture.fileName()));
            QVERIFY(picture.size() <= 150 * 1024);
            QImageReader reader(picture.filePath());
            QCOMPARE(reader.format(), QByteArray("jpeg"));
            QCOMPARE(reader.size(), QSize(600, 216));
        }
    }

    void aVersionUsesItsOwnFileOrTheNewestOlderOne_data()
    {
        QTest::addColumn<QString>("version");
        QTest::addColumn<QString>("file");
        QTest::newRow("its own") << "0.1.0-beta.6" << "0.1.0-beta.6.toml";
        QTest::newRow("a bugfix release without one") << "0.1.0-beta.7" << "0.1.0-beta.6.toml";
        QTest::newRow("numeric prerelease order") << "0.1.0-beta.10" << "0.1.0-beta.6.toml";
        QTest::newRow("the release after the betas") << "0.1.0" << "0.1.0-beta.6.toml";
        QTest::newRow("a later minor") << "0.3.1" << "0.2.0.toml";
        QTest::newRow("older than every file") << "0.1.0-beta.4" << "";
        QTest::newRow("not a version") << "dev" << "";
    }
    void aVersionUsesItsOwnFileOrTheNewestOlderOne()
    {
        QFETCH(QString, version);
        QFETCH(QString, file);
        QTemporaryDir folder;
        for (const char *name : {"0.1.0-beta.5.toml", "0.1.0-beta.6.toml", "0.2.0.toml", "notes.toml"})
            writeText(folder.filePath(QLatin1String(name)), "caption = \"x\"\n");
        const QString found = WhatsNewContent::fileFor(folder.path(), version);
        QCOMPARE(found.isEmpty() ? QString() : QFileInfo(found).fileName(), file);
    }

    void aFileShowsAtMostFourItemsInItsOrder()
    {
        QTemporaryDir folder;
        QByteArray toml = "caption = \"Look\"\npicture = \"0.2.0.jpg\"\n";
        for (int i = 1; i <= 6; ++i)
            toml += "[[item]]\nicon = \"theme\"\nname = \"Item " + QByteArray::number(i) + "\"\ntext = \"Text.\"\n";
        writeText(folder.filePath(QStringLiteral("0.2.0.toml")), toml);
        WhatsNewContent content;
        content.setFolder(folder.path());
        content.setVersion(QStringLiteral("0.2.0"));
        QCOMPARE(content.items().size(), WhatsNewContent::kMaxItems);
        QCOMPARE(content.items().first().toMap().value(QStringLiteral("name")).toString(), QStringLiteral("Item 1"));
        QCOMPARE(content.items().last().toMap().value(QStringLiteral("name")).toString(), QStringLiteral("Item 4"));
        QCOMPARE(content.picture(), QUrl::fromLocalFile(folder.filePath(QStringLiteral("0.2.0.jpg"))));
        content.setVersion(QStringLiteral("0.1.0"));
        QVERIFY(content.items().isEmpty());
        QVERIFY(content.caption().isEmpty());
    }

    void thePageTakesQuietsTokens_data()
    {
        QTest::addColumn<QSize>("size");
        QTest::newRow("1366x768") << QSize(1366, 768);
        QTest::newRow("1280x800") << QSize(1280, 800);
    }
    void thePageTakesQuietsTokens()
    {
        QFETCH(QSize, size);
        fillRecent(12);
        app->setProperty("session", QStringList{QStringLiteral("a.ass"), QStringLiteral("b.ass")});
        reload();
        showAt(size);

        QCOMPARE(item("homeQuickOpen")->width(), 360.0);
        QCOMPARE(item("homeFilter")->width(), 200.0);
        for (const char *name : {"homeNew", "homeOpen", "homeOpenFolder", "homeOpenVideo", "homeMore"}) {
            QVERIFY2(shown(name), name);
            QCOMPARE(item(name)->property("background").value<QQuickItem *>()->property("radius").toInt(), 6);
            QCOMPARE(inHome(name).top(), inHome("homeNew").top());
        }
        QCOMPARE(inHome("homeOpen").left() - inHome("homeNew").right(), 8.0);
        QCOMPARE(item("homeNew")->property("background").value<QQuickItem *>()->property("border").value<QObject *>()
                     ->property("color").value<QColor>(), theme::current().roles.accent);
        for (const char *name : {"homeContinue", "homeWhatsNew", "homePlugins"}) {
            QVERIFY2(shown(name), name);
            QCOMPARE(item(name)->property("radius").toInt(), 6);
        }
        QCOMPARE(inHome("homeWhatsNew").width(), 320.0);
        QCOMPARE(inHome("homeWhatsNew").left() - inHome("homeContinue").right(), 20.0);
        QCOMPARE(inHome("homePlugins").top() - inHome("homeWhatsNew").bottom(), 12.0);
        QCOMPARE(inHome("homeContinue").top() - inHome("homeNew").bottom(), 16.0);
        const qreal margin = std::max(24.0, (size.width() - 1120) / 2.0);
        QCOMPARE(inHome("homeNew").left(), margin);
        QCOMPARE(inHome("homeWhatsNew").right(), size.width() - margin);

        const QRectF page(0, 0, home->width(), home->height());
        for (const char *name : {"homeQuickOpen", "homeMore", "homeContinue", "homeRecentList", "homeWhatsNew", "homePlugins"})
            QVERIFY2(page.contains(inHome(name)), name);
        QVERIFY2(item("homeRecentList")->height() >= 3 * item("homeRecentRow0")->height(),
                 qPrintable(QString::number(item("homeRecentList")->height())));
        QCOMPARE(item("whatsNewHeading")->property("font").value<QFont>().weight(), QFont::DemiBold);
        shoot(QStringLiteral("home"));
    }

    void oneColumnUnderAThousandWide()
    {
        fillRecent(4);
        app->setProperty("session", QStringList{QStringLiteral("a.ass")});
        reload();
        showAt(QSize(900, 680));
        QVERIFY(shown("homeWhatsNew"));
        QVERIFY(!shown("whatsNewPicture"));
        QVERIFY(inHome("homeWhatsNew").top() >= inHome("homeContinue").bottom());
        QVERIFY(inHome("homeWhatsNew").bottom() <= inHome("homeRecentList").top());
        QVERIFY(item("homeWhatsNew")->height() <= 200);
        QVERIFY(!item("homeWhatsNew")->property("scrolls").toBool());
        QVERIFY(shown("whatsNewItem0"));
        QVERIFY(!shown("whatsNewItem3"));
        const QRectF card = inHome("homeWhatsNew");
        for (const char *name : {"whatsNewItem0", "whatsNewItem1", "whatsNewItem2", "whatsNewAll"})
            if (shown(name))
                QVERIFY2(card.contains(inHome(name)), name);
        QVERIFY(shown("whatsNewAll"));
        QCOMPARE(inHome("homePlugins").top(), inHome("homeWhatsNew").top());
        QVERIFY(inHome("homePlugins").left() > inHome("homeWhatsNew").right());
        QVERIFY(QRectF(0, 0, home->width(), home->height()).contains(inHome("homeRecentList")));
        shoot(QStringLiteral("home-narrow"));
    }

    void aScrollingCardKeepsItsTextWidthAndPutsTheBarInItsPadding()
    {
        QQmlComponent component(engine.get());
        component.setData(kCardQml, QUrl(QStringLiteral("qrc:/home-card-test.qml")));
        QVERIFY2(component.isReady(), qPrintable(component.errorString()));
        std::unique_ptr<QQuickWindow> cardWindow(qobject_cast<QQuickWindow *>(component.create()));
        QVERIFY(cardWindow);
        cardWindow->show();
        QVERIFY(QTest::qWaitForWindowExposed(cardWindow.get()));
        QQuickItem *card = findItem(cardWindow->contentItem(), QStringLiteral("card"));
        QQuickItem *words = findItem(card, QStringLiteral("words"));
        QQuickItem *bar = findItem(card, QStringLiteral("homeCardScrollBar"));
        QVERIFY(card && words && bar);
        const qreal padding = card->property("padding").toReal();
        bool scrolled = false;
        bool still = false;
        for (int height = 40; height <= 400; height += 2) {
            card->setHeight(height);
            QVERIFY2(QQuickTest::qWaitForPolish(cardWindow.get(), 2000), qPrintable(QString::number(height)));
            QCOMPARE(words->width(), card->width() - 2 * padding);
            const bool scrolls = card->property("scrolls").toBool();
            QCOMPARE(bar->isVisible(), scrolls);
            if (!scrolls) {
                still = true;
                continue;
            }
            scrolled = true;
            const QRectF barRect = bar->mapRectToItem(card, QRectF(0, 0, bar->width(), bar->height()));
            const qreal textRight = words->mapToItem(card, QPointF(words->width(), 0)).x();
            QVERIFY2(barRect.left() >= textRight && barRect.right() <= card->width(), qPrintable(QString::number(height)));
        }
        QVERIFY(scrolled && still);
    }

    void continueShowsOneStateInOrder()
    {
        showAt(QSize(1366, 768));
        QVERIFY(!item("homeContinue")->isVisible());

        app->setProperty("session", QStringList{QStringLiteral("a.ass"), QStringLiteral("b.ass"), QStringLiteral("c.ass"),
                                                QStringLiteral("d.ass"), QStringLiteral("e.ass")});
        reload();
        QCOMPARE(item("homeContinue")->property("shows").toString(), QStringLiteral("session"));
        QCOMPARE(text("homeContinueTitle"), QStringLiteral("Continue where you left off"));
        QCOMPARE(text("homeContinueLine"), QStringLiteral("5 documents · a.ass, b.ass, c.ass and 2 more"));
        QVERIFY(shown("homeContinueRestore"));
        QCOMPARE(accessibleName(item("homeContinue")), QStringLiteral("Continue: Continue where you left off"));

        app->setProperty("project", QStringLiteral("Sprite Fright"));
        app->setProperty("tabs", QStringList{QStringLiteral("01.ass"), QStringLiteral("02.ass")});
        reload();
        QCOMPARE(item("homeContinue")->property("shows").toString(), QStringLiteral("project"));
        QCOMPARE(text("homeContinueTitle"), QStringLiteral("Sprite Fright"));
        QCOMPARE(text("homeContinueLine"), QStringLiteral("Last tabs: 01.ass, 02.ass"));
        QCOMPARE(text("homeReopenTabs"), QStringLiteral("Reopen last tabs (2)"));
        QVERIFY(shown("homeContinueLastSession"));
        QVERIFY(!shown("homeContinueRestore"));

        offer->setProperty("names", QStringList{QStringLiteral("x.ass")});
        offer->setProperty("restorable", true);
        offer->setProperty("kind", QStringLiteral("ask"));
        QCOMPARE(item("homeContinue")->property("shows").toString(), QStringLiteral("ask"));
        QCOMPARE(text("homeContinueTitle"), QStringLiteral("Restore the last session?"));
        QCOMPARE(text("homeContinueLine"), QStringLiteral("1 document · x.ass"));
        QVERIFY(shown("homeContinueAlways"));
        QVERIFY(shown("homeContinueRestore"));
        QVERIFY(!shown("homeReopenTabs"));

        offer->setProperty("autosaveCount", 2);
        offer->setProperty("kind", QStringLiteral("crash"));
        QCOMPARE(item("homeContinue")->property("shows").toString(), QStringLiteral("crash"));
        QCOMPARE(text("homeContinueTitle"), QStringLiteral("HikariSub did not close properly"));
        QVERIFY(text("homeContinueLine").endsWith(QStringLiteral("Unsaved work in 2 documents was autosaved.")));
        QCOMPARE(item("homeContinue")->property("border").value<QObject *>()->property("color").value<QColor>(),
                 theme::current().roles.warning);
        for (const char *name : {"homeContinueDismiss", "homeContinueAutosaves", "homeContinueRestore"})
            QVERIFY2(shown(name), name);
        QCOMPARE(text("homeContinueRestore"), QStringLiteral("Restore session"));
        QCOMPARE(accessibleName(item("homeContinue")), QStringLiteral("Continue: HikariSub did not close properly"));
        QVERIFY(inHome("homeContinueDismiss").right() <= inHome("homeContinueAutosaves").left());
        QVERIFY(inHome("homeContinueAutosaves").right() <= inHome("homeContinueRestore").left());
        shoot(QStringLiteral("home-crash"));

        QVERIFY(QMetaObject::invokeMethod(item("homeContinueDismiss"), "clicked"));
        QCOMPARE(item("homeContinue")->property("shows").toString(), QStringLiteral("project"));
    }

    void whatsNewShowsTwoItemsBesideContinueAndClosesForThisVersion()
    {
        fillRecent(3);
        showAt(QSize(1366, 768));
        QVERIFY(shown("homeWhatsNew"));
        QCOMPARE(text("whatsNewHeading"), QStringLiteral("New in 0.1.0-beta.6"));
        QVERIFY(shown("whatsNewPicture"));
        QVERIFY(shown("whatsNewItem3"));

        app->setProperty("session", QStringList{QStringLiteral("a.ass")});
        reload();
        QTRY_VERIFY(shown("whatsNewItem1"));
        QVERIFY(!item("whatsNewItem2"));

        QSignalSpy all(home, SIGNAL(allNewsRequested()));
        QVERIFY(QMetaObject::invokeMethod(item("whatsNewAll"), "clicked"));
        QCOMPARE(all.size(), 1);

        QVERIFY(QMetaObject::invokeMethod(item("whatsNewClose"), "clicked"));
        QCOMPARE(setting("home.whatsNewClosed").toString(), QStringLiteral("0.1.0-beta.6"));
        QVERIFY(!item("homeWhatsNew")->isVisible());
        home->setProperty("version", QStringLiteral("0.1.0-beta.7"));
        QVERIFY(item("homeWhatsNew")->isVisible());
        QCOMPARE(text("whatsNewHeading"), QStringLiteral("New in 0.1.0-beta.7"));
    }

    void thePluginsCardFollowsWhatIsInstalledAndWaiting()
    {
        showAt(QSize(1366, 768));
        QObject *manager = app->property("pluginManager").value<QObject *>();
        QObject *market = app->property("pluginMarketplace").value<QObject *>();
        QCOMPARE(text("homePluginsLine"), QStringLiteral("Official plugins add formats, presets and themes."));
        QVERIFY(shown("homePluginsMarketplace"));
        QVERIFY(!shown("homePluginsManage"));
        QVERIFY(!shown("homePluginsUpdates"));

        manager->setProperty("plugins", QVariantList{plugin(QStringLiteral("Alpha"), true), plugin(QStringLiteral("Beta"), true),
                                                     plugin(QStringLiteral("Gamma"), true), plugin(QStringLiteral("Delta"), true),
                                                     plugin(QStringLiteral("Off"), false)});
        QCOMPARE(text("homePluginsLine"), QStringLiteral("4 on · Alpha, Beta, Gamma…"));
        QVERIFY(shown("homePluginsManage"));
        QVERIFY(!shown("homePluginsUpdateAll"));

        market->setProperty("updates", 2);
        QVERIFY(shown("homePluginsUpdates"));
        QCOMPARE(text("homePluginsUpdates"), QStringLiteral("2 updates"));
        QVERIFY(shown("homePluginsUpdateAll"));
        QVERIFY(!shown("homePluginsManage"));
        QVERIFY(QMetaObject::invokeMethod(item("homePluginsUpdateAll"), "clicked"));
        QCOMPARE(market->property("updateAllCalls").toInt(), 1);

        manager->setProperty("plugins", QVariantList{plugin(QStringLiteral("Alpha"), true, QStringLiteral("2.0.0"))});
        QVERIFY(text("homePluginsLine").endsWith(QStringLiteral("1 update asks for more permissions.")));
        QVERIFY(shown("homePluginsReview"));
        QVERIFY(!shown("homePluginsUpdateAll"));
        QSignalSpy plugins(home, SIGNAL(pluginsRequested(QString, QString)));
        QVERIFY(QMetaObject::invokeMethod(item("homePluginsReview"), "clicked"));
        QCOMPARE(plugins.first(), (QVariantList{QStringLiteral("installed"), QStringLiteral("com.example.alpha")}));

        setSetting("plugins.checkUpdates", false);
        QVERIFY(!shown("homePluginsUpdates"));
        QVERIFY(text("homePluginsLine").contains(QStringLiteral("Update checks are off.")));
        QSignalSpy setting(home, SIGNAL(settingRequested(QString)));
        QVERIFY(QMetaObject::invokeMethod(item("homePluginsLine"), "linkActivated", Q_ARG(QString, QStringLiteral("settings"))));
        QCOMPARE(setting.first().first().toString(), QStringLiteral("plugins.checkUpdates"));
    }

    void theAiCardShowsWhileAiIsOffUntilClosed()
    {
        showAt(QSize(1366, 768));
        QVERIFY(!item("homeAi")->isVisible());
        setSetting("ai.off", true);
        QVERIFY(shown("homeAi"));
        QSignalSpy turnOn(home, SIGNAL(aiTurnOnRequested()));
        QVERIFY(QMetaObject::invokeMethod(item("homeAiTurnOn"), "clicked"));
        QCOMPARE(turnOn.size(), 1);
        QVERIFY(QMetaObject::invokeMethod(item("homeAiClose"), "clicked"));
        QCOMPARE(setting("home.aiCardClosed").toBool(), true);
        QVERIFY(!item("homeAi")->isVisible());
    }

    void recentSwitchesBetweenFilesAndProjectsAndKeepsTheChoice()
    {
        fillRecent(2);
        showAt(QSize(1366, 768));
        QVERIFY(!item("homeRecentTab")->isVisible());
        app->setProperty("projectRows", QVariantList{recentRow(QStringLiteral("Sprite Fright"), QStringLiteral("/shows/sprite"))});
        reload();
        QVERIFY(shown("homeRecentTab"));
        QCOMPARE(item("homeRecentList")->property("count").toInt(), 2);
        QVERIFY(QMetaObject::invokeMethod(item("homeRecentTab"), "activated", Q_ARG(int, 1)));
        QCOMPARE(setting("home.recentTab").toString(), QStringLiteral("projects"));
        QTRY_COMPARE(item("homeRecentList")->property("count").toInt(), 1);
        QCOMPARE(accessibleName(item("homeRecentList")), QStringLiteral("Recent projects"));
        shoot(QStringLiteral("home-projects"));
        app->setProperty("projectRows", QVariantList());
        reload();
        QVERIFY(!item("homeRecentTab")->isVisible());
        QCOMPARE(item("homeRecentList")->property("count").toInt(), 2);
    }

    void anEmptyListOffersImportsWithoutAFrameAndAFilterSaysWhatItMissed()
    {
        showAt(QSize(1366, 768));
        QVERIFY(shown("homeNoRecent"));
        QCOMPARE(item("homeRecentBox")->property("border").value<QObject *>()->property("width").toReal(), 0.0);
        QVERIFY(!item("homeFilter")->isVisible());
        QSignalSpy commands(home, SIGNAL(commandRequested(QString)));
        QVERIFY(QMetaObject::invokeMethod(item("homeEmptyImportText"), "clicked"));
        QVERIFY(QMetaObject::invokeMethod(item("homeEmptyImportSettings"), "clicked"));
        QCOMPARE(commands.at(0).first().toString(), QStringLiteral("GLOBAL_IMPORT_TEXT"));
        QCOMPARE(commands.at(1).first().toString(), QStringLiteral("GLOBAL_IMPORT_LEGACY_SETTINGS"));
        QVERIFY(QMetaObject::invokeMethod(home, "takeFocus"));
        QCOMPARE(window->activeFocusItem(), item("homeNew"));
        shoot(QStringLiteral("home-empty"));

        fillRecent(2);
        QCOMPARE(item("homeRecentBox")->property("border").value<QObject *>()->property("width").toReal(), 1.0);
        item("homeFilter")->setProperty("text", QStringLiteral("ep03"));
        QVERIFY(shown("homeNoMatch"));
        QCOMPARE(text("homeNoMatch"), QStringLiteral("Nothing matches “ep03”."));
    }

    void theQuickOpenFieldOpensQuickOpenWithWhatIsTyped()
    {
        showAt(QSize(1366, 768));
        QSignalSpy opened(home, SIGNAL(quickOpenRequested(QString)));
        QQuickItem *field = item("homeQuickOpen");
        field->forceActiveFocus(Qt::TabFocusReason);
        QTest::keyClick(window.get(), Qt::Key_Greater, Qt::ShiftModifier);
        QTest::keyClick(window.get(), Qt::Key_Return);
        QCOMPARE(opened.size(), 2);
        QCOMPARE(opened.at(0).first().toString(), QStringLiteral(">"));
        QCOMPARE(opened.at(1).first().toString(), QString());
        QCOMPARE(field->property("keys").toString(), QStringLiteral("Ctrl-P"));
        QObject *keys = window->property("keys").value<QObject *>();
        keys->setProperty("keys", QVariantMap());
        QCOMPARE(field->property("keys").toString(), QString());
        QCOMPARE(item("homeOpenFolder")->property("keys").toString(), QString());
    }

    void tabGoesThroughThePageInTheSpecsOrder()
    {
        fillRecent(2);
        app->setProperty("session", QStringList{QStringLiteral("a.ass")});
        reload();
        showAt(QSize(1366, 768));
        item("homeQuickOpen")->forceActiveFocus(Qt::TabFocusReason);
        const QStringList order{QStringLiteral("homeNew"), QStringLiteral("homeOpen"), QStringLiteral("homeOpenFolder"),
                                QStringLiteral("homeOpenVideo"), QStringLiteral("homeMore"), QStringLiteral("homeContinueRestore"),
                                QStringLiteral("homeFilter"), QStringLiteral("homeRecentRow0"), QStringLiteral("whatsNewClose")};
        for (const QString &name : order) {
            QTest::keyClick(window.get(), Qt::Key_Tab);
            QQuickItem *focused = window->activeFocusItem();
            while (focused && focused->objectName().isEmpty())
                focused = focused->parentItem();
            QVERIFY(focused);
            QCOMPARE(focused->objectName(), name);
        }
        item("homeOpen")->forceActiveFocus(Qt::TabFocusReason);
        QTest::keyClick(window.get(), Qt::Key_Right);
        QCOMPARE(window->activeFocusItem(), item("homeOpenFolder"));
        QTest::keyClick(window.get(), Qt::Key_Left);
        QCOMPARE(window->activeFocusItem(), item("homeOpen"));
        QTest::keyClick(window.get(), Qt::Key_F, Qt::ControlModifier);
        QVERIFY(item("homeFilter")->hasActiveFocus());
        QTest::keyClick(window.get(), Qt::Key_X);
        QTest::keyClick(window.get(), Qt::Key_Escape);
        QCOMPARE(text("homeFilter"), QString());
        QTest::keyClick(window.get(), Qt::Key_Escape);
        QVERIFY(item("homeRecentList")->hasActiveFocus());
    }

    void moreOpensItsMenuWithTheCatalogueRow()
    {
        showAt(QSize(1366, 768));
        QObject *menu = home->findChild<QObject *>(QStringLiteral("homeMoreMenu"));
        QVERIFY(menu);
        QVERIFY(QMetaObject::invokeMethod(item("homeMore"), "clicked"));
        QTRY_VERIFY(menu->property("opened").toBool());
        QObject *catalogue = home->findChild<QObject *>(QStringLiteral("homeMoreCatalogue"));
        QCOMPARE(catalogue->property("text").toString(), QStringLiteral("New files use no catalogue…"));
        setSetting("new.styleCatalog", QStringLiteral("Fansub basics"));
        QCOMPARE(catalogue->property("text").toString(), QStringLiteral("New files use: Fansub basics…"));
        QSignalSpy setting(home, SIGNAL(settingRequested(QString)));
        QVERIFY(QMetaObject::invokeMethod(catalogue, "triggered"));
        QCOMPARE(setting.first().first().toString(), QStringLiteral("new.styleCatalog"));
        shoot(QStringLiteral("home-more"));
    }
};

QTEST_MAIN(HomePageTests)
#include "home_page_tests.moc"
