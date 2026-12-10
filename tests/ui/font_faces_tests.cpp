#include "automation_services_qt.h"
#include "font_faces.h"

#include "hikari/application/subtitle_render.h"

#include <QFontDatabase>
#include <QRawFont>
#include <QtTest>

#include <string>
#include <thread>
#include <vector>

using namespace hikari;

class FontFacesTest : public QObject {
    Q_OBJECT
private slots:
    void eachFamilyInItsOwnFace()
    {
        QString text;
        for (const QString &family : QFontDatabase::families()) {
            if (QFontDatabase::isPrivateFamily(family) || !QFontDatabase::writingSystems(family).contains(QFontDatabase::Latin))
                continue;
            const QRawFont raw = QRawFont::fromFont(QFont(family));
            if (raw.isValid() && std::all_of(family.cbegin(), family.cend(), [&](QChar c) { return raw.supportsCharacter(c); })) {
                text = family;
                break;
            }
        }
        if (text.isEmpty())
            QSKIP("no system text font");
        const auto family = [](const char *file) {
            const int id = QFontDatabase::addApplicationFont(QString::fromUtf8(file));
            return id >= 0 ? QFontDatabase::applicationFontFamilies(id).value(0) : QString();
        };
        const QString symbol = family(HIKARI_SYMBOL_FONT);
        QVERIFY(!symbol.isEmpty());
        const QString noLetters = family(HIKARI_NO_LETTERS_FONT);
        QVERIFY(!noLetters.isEmpty());

        ui::FontFaces faces;
        QCOMPARE(faces.lookups(), 0);
        const QVariantMap own = faces.face(text);
        QCOMPARE(own.value(QStringLiteral("family")).toString(), text);
        QCOMPARE(own.value(QStringLiteral("sample")).toString(), QString());
        const QVariantMap pictures = faces.face(symbol);
        QCOMPARE(pictures.value(QStringLiteral("family")).toString(), symbol);
        QCOMPARE(pictures.value(QStringLiteral("sample")).toString(), QStringLiteral("AaBbYyZz"));
        const QVariantMap neither = faces.face(noLetters);
        QCOMPARE(neither.value(QStringLiteral("family")).toString(), QString());
        QCOMPARE(neither.value(QStringLiteral("sample")).toString(), QString());
        const QVariantMap missing = faces.face(QStringLiteral("External extra.ttf"));
        QCOMPARE(missing.value(QStringLiteral("family")).toString(), QString());
        QCOMPARE(missing.value(QStringLiteral("sample")).toString(), QString());
        QCOMPARE(faces.face(QString()).value(QStringLiteral("family")).toString(), QString());
        QCOMPARE(faces.lookups(), 5);
        QCOMPARE(faces.face(text), own);
        QCOMPARE(faces.lookups(), 5);

        QSignalSpy revision(&faces, &ui::FontFaces::revisionChanged);
        const int before = faces.revision();
        faces.forget();
        QCOMPARE(faces.lookups(), 0);
        QCOMPARE(faces.revision(), before + 1);
        QCOMPARE(faces.face(text), own);
        QCOMPARE(faces.lookups(), 1);
        QFontDatabase::removeApplicationFont(QFontDatabase::addApplicationFont(QString::fromUtf8(HIKARI_SYMBOL_FONT)));
        QTRY_VERIFY(revision.size() >= 2);
        QCOMPARE(faces.lookups(), 0);
    }

    void textMeasureCachesAcrossPortsAndInvalidatesOnReload()
    {
        ui::QtTextMeasurePort::clearSharedCache();
        const std::vector<std::string> style{"Default", "DejaVu Sans", "40", "&H00FFFFFF", "&H000000FF", "&H00000000",
                                             "&H00000000", "0", "0", "0", "0", "100", "100", "0", "0", "1", "2", "0",
                                             "2", "10", "10", "10", "1"};
        std::vector<std::string> scaled = style;
        scaled[11] = "150";
        scaled[12] = "80";
        std::vector<std::string> spaced = style;
        spaced[13] = "2.5";

        ui::QtTextMeasurePort first;
        ui::QtTextMeasurePort second;

        const auto empty = first.measure(style, "");
        QVERIFY(empty.has_value());
        QCOMPARE(empty->width, 0.0);

        const auto beforeFirst = ui::QtTextMeasurePort::shapedCalls();
        const auto cold = first.measure(style, "Karaoke syllable");
        QVERIFY(cold.has_value());
        QVERIFY(cold->width > 0.0);
        QCOMPARE(ui::QtTextMeasurePort::shapedCalls(), beforeFirst + 1);

        const auto cachedSame = first.measure(style, "Karaoke syllable");
        QVERIFY(cachedSame.has_value());
        QCOMPARE(cachedSame->width, cold->width);
        QCOMPARE(cachedSame->height, cold->height);
        QCOMPARE(cachedSame->descent, cold->descent);
        QCOMPARE(cachedSame->externalLeading, cold->externalLeading);
        QCOMPARE(ui::QtTextMeasurePort::shapedCalls(), beforeFirst + 1);

        const auto cachedOther = second.measure(style, "Karaoke syllable");
        QVERIFY(cachedOther.has_value());
        QCOMPARE(cachedOther->width, cold->width);
        QCOMPARE(ui::QtTextMeasurePort::shapedCalls(), beforeFirst + 1);

        const auto cachedScaled = second.measure(scaled, "Karaoke syllable");
        QVERIFY(cachedScaled.has_value());
        QCOMPARE(cachedScaled->width, static_cast<double>(1.5f * static_cast<float>(cold->width)));
        QCOMPARE(cachedScaled->height, static_cast<double>(0.8f * static_cast<float>(cold->height)));
        QCOMPARE(ui::QtTextMeasurePort::shapedCalls(), beforeFirst + 1);

        const auto spacedCold = first.measure(spaced, "Spacing");
        QVERIFY(spacedCold.has_value());
        const auto spacedHot = second.measure(spaced, "Spacing");
        QVERIFY(spacedHot.has_value());
        QCOMPARE(spacedHot->width, spacedCold->width);

        const std::vector<std::string> batch{"Karaoke syllable", "", "Batch one", "Batch two", "Batch one"};
        const auto beforeBatch = ui::QtTextMeasurePort::shapedCalls();
        const auto many = first.measureMany(style, batch);
        QCOMPARE(many.size(), batch.size());
        QCOMPARE(many[0]->width, cold->width);
        QCOMPARE(many[1]->width, 0.0);
        QVERIFY(many[2].has_value() && many[3].has_value());
        QCOMPARE(many[4]->width, many[2]->width);
        QCOMPARE(ui::QtTextMeasurePort::shapedCalls(), beforeBatch + 2);

        const auto beforeSecondBatch = ui::QtTextMeasurePort::shapedCalls();
        const auto manyCached = second.measureMany(style, batch);
        QCOMPARE(ui::QtTextMeasurePort::shapedCalls(), beforeSecondBatch);
        for (std::size_t i = 0; i < batch.size(); ++i)
            QCOMPARE(manyCached[i]->width, many[i]->width);

        application::reloadSubtitleFonts();
        const auto beforeReload = ui::QtTextMeasurePort::shapedCalls();
        const auto afterReload = first.measure(style, "Karaoke syllable");
        QVERIFY(afterReload.has_value());
        QCOMPARE(afterReload->width, cold->width);
        QCOMPARE(ui::QtTextMeasurePort::shapedCalls(), beforeReload + 1);

        std::vector<std::jthread> workers;
        std::vector<double> widths(4, 0.0);
        for (std::size_t t = 0; t < 4; ++t) {
            workers.emplace_back([&, t] {
                for (int i = 0; i < 50; ++i) {
                    const auto e = first.measure(style, "Concurrent " + std::to_string(i % 8));
                    if (e)
                        widths[t] += e->width;
                }
            });
        }
        workers.clear();
        for (std::size_t t = 1; t < 4; ++t)
            QCOMPARE(widths[t], widths[0]);
    }
};

QTEST_MAIN(FontFacesTest)
#include "font_faces_tests.moc"
