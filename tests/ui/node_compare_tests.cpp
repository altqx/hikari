#include "node_effects_controller.h"

#include "hikari/application/edit_session.h"
#include "hikari/application/node_effects.h"
#include "hikari/application/node_graph.h"
#include "hikari/core/ass_load.h"
#include "theme.h"

#include <QQmlEngine>
#include <QQmlExtensionPlugin>
#include <QQuickItem>
#include <QQuickView>
#include <QtTest>

#include <atomic>
#include <condition_variable>
#include <cstring>
#include <mutex>
#include <optional>
#include <set>
#include <string>

Q_IMPORT_QML_PLUGIN(Hikari_UiPlugin)

using namespace hikari;
using ui::NodeEffectsController;

namespace {

core::Document fixture()
{
    QFile f(QStringLiteral(HIKARI_KARAOKE_PRESET_FIXTURES "/fixture.ass"));
    if (!f.open(QIODevice::ReadOnly))
        return {};
    const QByteArray data = f.readAll();
    std::vector<std::byte> bytes(static_cast<std::size_t>(data.size()));
    std::memcpy(bytes.data(), data.constData(), bytes.size());
    return core::loadAss(bytes).document;
}

core::Document threeLinesDocument()
{
    const char *ass =
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n"
        "[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
        "Style: Default,Sans,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\n\n"
        "[Events]\n"
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}one\n"
        "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\k50}two\n"
        "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{\\k50}three\n";
    const auto bytes = std::as_bytes(std::span(ass, std::strlen(ass)));
    return core::loadAss(bytes).document;
}

class FakeHotkeys : public QObject {
    Q_OBJECT
    Q_PROPERTY(int keys READ keys NOTIFY keysChanged)

public:
    QString accel = QStringLiteral("\\");

    int keys() const { return m_revision; }

    void setAccel(QString next)
    {
        accel = std::move(next);
        ++m_revision;
        emit keysChanged();
    }

    Q_INVOKABLE QString accelOf(const QString &symbol, int) const
    {
        if (symbol == QLatin1String("NODE_GRAPH_COMPARE_SOURCE") || symbol == QLatin1String("VIDEO_COMPARE_SOURCE"))
            return accel;
        return {};
    }

signals:
    void keysChanged();

private:
    int m_revision = 1;
};

struct GatedMeasure : application::TextMeasurePort {
    std::mutex mutex;
    std::condition_variable cv;
    bool blockNext = false;
    bool blocked = false;
    bool released = false;
    std::set<std::string> measured;

    std::optional<application::TextExtents> measure(const std::vector<std::string> &, const std::string &text) override
    {
        std::unique_lock lock(mutex);
        measured.emplace(text);
        if (blockNext && !released) {
            blocked = true;
            cv.notify_all();
            cv.wait(lock, [this] { return released; });
        }
        return application::TextExtents{double(text.size()) * 10.0, 20.0, 4.0, 0.0};
    }

    void release()
    {
        std::scoped_lock lock(mutex);
        released = true;
        cv.notify_all();
    }
};

}

class NodeCompareTests : public QObject {
    Q_OBJECT

    std::optional<application::EditSession> m_session;
    std::unique_ptr<NodeEffectsController> m_controller;
    std::unique_ptr<QQuickView> m_view;

    NodeEffectsController &controller() { return *m_controller; }

    static QQuickItem *named(QQuickItem *from, const QString &name)
    {
        if (!from || from->objectName() == name)
            return from;
        for (QQuickItem *child : from->childItems())
            if (QQuickItem *found = named(child, name))
                return found;
        return nullptr;
    }

    QQuickItem *item(const QString &name) const
    {
        return m_view ? named(m_view->rootObject(), name) : nullptr;
    }

private slots:
    void init()
    {
        m_session.emplace(fixture());
        m_controller = std::make_unique<NodeEffectsController>();
        m_controller->setSessionSource([this] { return &*m_session; });
        m_controller->setEditable(true);
        m_controller->setDelays(0, 60000);
        m_controller->setShown(true);
    }

    void cleanup()
    {
        m_view.reset();
        m_controller.reset();
        m_session.reset();
    }

    void shortPressTogglesCompareAndHoldShowsSourceUntilRelease()
    {
        qint64 now = 1000;
        controller().setCompareClock([&] { return now; });
        QVERIFY(controller().addPreset(0));
        QTRY_VERIFY(controller().videoPreview());
        QVERIFY(!controller().comparingSource());

        controller().compareKeyPressed(false);
        QVERIFY(controller().comparingSource());
        now += 120;
        controller().compareKeyReleased(false);
        QVERIFY(controller().comparingSource());

        now += 50;
        controller().compareKeyPressed(false);
        QVERIFY(controller().comparingSource());
        now += 100;
        controller().compareKeyReleased(false);
        QVERIFY(!controller().comparingSource());

        now += 50;
        controller().compareKeyPressed(false);
        QVERIFY(controller().comparingSource());
        now += 200;
        controller().compareKeyPressed(true);
        QVERIFY(controller().comparingSource());
        now += 150;
        controller().compareKeyReleased(false);
        QVERIFY(!controller().comparingSource());

        now += 50;
        controller().compareKeyPressed(false);
        QVERIFY(controller().comparingSource());
        controller().cancelCompareHold();
        QVERIFY(!controller().comparingSource());
    }

    void compareDocumentShowsTheSourceWithoutTheGraphsLines()
    {
        QVERIFY(controller().addPreset(0));
        controller().commit();
        QTRY_VERIFY(controller().videoPreview());
        QVERIFY(controller().apply(false));
        QTRY_VERIFY(controller().applying().isEmpty());
        QTRY_VERIFY(controller().videoPreview());

        const std::u8string graphName = controller().name().toUtf8().toStdString()
                                            .empty()
                                            ? std::u8string()
                                            : std::u8string(reinterpret_cast<const char8_t *>(controller().name().toUtf8().constData()));
        const auto hasGenerated = [&](const core::Document &doc) {
            return std::ranges::any_of(doc.lines(), [&](const core::LineRecord *l) {
                return application::isGeneratedBy(*l, graphName) && l->generatedFrom.value == controller().source();
            });
        };
        const auto sourceCommented = [&](const core::Document &doc) {
            for (const core::LineRecord *l : doc.lines())
                if (l->id.value == controller().source())
                    return l->comment;
            return false;
        };

        const auto previewDoc = controller().videoDocument(m_session->document());
        QVERIFY(previewDoc.has_value());
        QVERIFY(hasGenerated(*previewDoc));
        QVERIFY(sourceCommented(*previewDoc));

        controller().setComparingSource(true);
        const auto sourceDoc = controller().videoDocument(m_session->document());
        QVERIFY(sourceDoc.has_value());
        QVERIFY(!hasGenerated(*sourceDoc));
        QVERIFY(!sourceCommented(*sourceDoc));

        controller().setComparingSource(false);
        const auto backDoc = controller().videoDocument(m_session->document());
        QVERIFY(backDoc.has_value());
        QVERIFY(hasGenerated(*backDoc));
        QVERIFY(sourceCommented(*backDoc));
    }

    void badgeIsACheckableButtonWithTooltipAndSourceState()
    {
        QVERIFY(controller().addPreset(0));
        QTRY_VERIFY(controller().videoPreview());

        FakeHotkeys hotkeys;
        m_view = std::make_unique<QQuickView>();
        auto *menuKeys = m_view->engine()->singletonInstance<QObject *>("Hikari.Ui", "MenuKeys");
        QVERIFY(menuKeys);
        menuKeys->setProperty("hotkeys", QVariant::fromValue(&hotkeys));
        m_view->setInitialProperties({{QStringLiteral("controller"), QVariant::fromValue(&controller())}});
        m_view->loadFromModule("Hikari.Ui", "VideoNodeBadge");
        QVERIFY2(m_view->rootObject(),
                 qPrintable(m_view->errors().isEmpty() ? QString() : m_view->errors().front().toString()));
        m_view->resize(360, 60);
        m_view->show();
        QVERIFY(QTest::qWaitForWindowExposed(m_view.get()));

        QQuickItem *badge = m_view->rootObject();
        QVERIFY(badge->property("checkable").toBool());
        QVERIFY(!badge->property("checked").toBool());
        QCOMPARE(badge->property("compareTip").toString(), QStringLiteral("Compare with the source (\\)"));
        QCOMPARE(item(QStringLiteral("videoNodeBadgeDot"))->property("color").value<QColor>(),
                 ui::theme::current().roles.accent);

        hotkeys.setAccel(QStringLiteral("Ctrl-B"));
        QTRY_COMPARE(badge->property("compareTip").toString(), QStringLiteral("Compare with the source (Ctrl+B)"));

        QTest::mouseClick(m_view.get(), Qt::LeftButton, {}, QPoint(int(badge->width() / 2), int(badge->height() / 2)));
        QTRY_VERIFY(controller().comparingSource());
        QVERIFY(badge->property("checked").toBool());
        QVERIFY(item(QStringLiteral("videoNodeBadgeText"))->property("text").toString().contains(
            QStringLiteral("Source</span> · line %1").arg(controller().sourceNumber())));
        QCOMPARE(item(QStringLiteral("videoNodeBadgeDot"))->property("color").value<QColor>(),
                 ui::theme::current().roles.muted);

        controller().setComparingSource(false);
        QTRY_VERIFY(!badge->property("checked").toBool());
        QCOMPARE(item(QStringLiteral("videoNodeBadgeDot"))->property("color").value<QColor>(),
                 ui::theme::current().roles.accent);
    }

    void scrubbingReplacesAnInProgressPreviewRun()
    {
        m_session.emplace(threeLinesDocument());
        GatedMeasure gate;
        controller().setMeasure(&gate);
        controller().refresh();
        QVERIFY(controller().addPreset(0));
        QTRY_VERIFY(controller().videoPreview());

        const QVariantList sources = controller().sources();
        QCOMPARE(sources.size(), 3);
        const qulonglong line1 = sources[0].toMap().value(QStringLiteral("line")).toULongLong();
        const qulonglong line3 = sources[2].toMap().value(QStringLiteral("line")).toULongLong();
        QCOMPARE(controller().source(), line1);

        {
            std::scoped_lock lock(gate.mutex);
            gate.measured.clear();
            gate.blockNext = true;
        }
        controller().videoTimeChanged(3500);
        {
            std::unique_lock lock(gate.mutex);
            QVERIFY(gate.cv.wait_for(lock, std::chrono::seconds(5), [&] { return gate.blocked; }));
        }
        controller().videoTimeChanged(1500);
        controller().videoTimeChanged(5500);
        gate.release();

        QCOMPARE(controller().source(), line3);
        QTRY_VERIFY(controller().videoPreview() && !controller().previewLines().isEmpty() &&
                    controller().previewLines().first().toMap().value(QStringLiteral("text")).toString().contains(QStringLiteral("three")));
        {
            std::scoped_lock lock(gate.mutex);
            QVERIFY(!gate.measured.contains("one"));
        }
        controller().setMeasure(nullptr);
    }
};

QTEST_MAIN(NodeCompareTests)
#include "node_compare_tests.moc"
