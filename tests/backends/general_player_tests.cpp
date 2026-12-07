#include "hikari/application/audio_devices.h"
#include "hikari/application/video_session.h"
#include "hikari/backends/ffms_indexed_source.h"
#include "hikari/backends/libass_renderer.h"
#include "hikari/backends/qt_audio_devices.h"
#include "hikari/backends/qt_general_player.h"
#include "hikari/backends/video_frame_bgra.h"

#include <QAudioDevice>
#include <QElapsedTimer>
#include <QImage>
#include <QMediaDevices>
#include <QProcess>
#include <QSignalSpy>
#include <QVideoFrame>
#include <QtTest>

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <optional>
#include <thread>

using hikari::application::AudioOutputRouting;
using hikari::application::Chapter;
using hikari::application::MediaDescription;
using hikari::application::OutputRoute;
using hikari::application::PlayerError;
using hikari::application::SeekResult;
using hikari::backends::FfmsIndexedSource;
using hikari::backends::QtAudioDevices;
using hikari::backends::QtGeneralPlayer;

namespace {

std::string fixture(const char *kind)
{
    return std::string(HIKARI_MEDIA_FIXTURES) + "/" + kind + ".mkv";
}

std::string webm(const QString &name)
{
    return std::string(HIKARI_WEBM_FIXTURES) + "/" + name.toStdString();
}

int barcode(const QVideoFrame &frame)
{
    const QImage image = frame.toImage().convertToFormat(QImage::Format_RGB32);
    if (image.isNull())
        return -1;
    int value = 0;
    for (int by = 0; by < 4; ++by)
        for (int bx = 0; bx < 4; ++bx) {
            const QRgb p = image.pixel((2 * bx + 1) * image.width() / 8, (2 * by + 1) * image.height() / 8);
            if ((qRed(p) + qGreen(p) + qBlue(p)) / 3 > 128)
                value |= 1 << (by * 4 + bx);
        }
    return value;
}

int barcode(const hikari::application::IndexedFrame &frame)
{
    int value = 0;
    for (int by = 0; by < 4; ++by)
        for (int bx = 0; bx < 4; ++bx) {
            const int x = (2 * bx + 1) * frame.width / 8, y = (2 * by + 1) * frame.height / 8;
            const auto *p = reinterpret_cast<const std::uint8_t *>(frame.bgra.data()) + y * frame.stride + x * 4;
            if ((p[0] + p[1] + p[2]) / 3 > 128)
                value |= 1 << (by * 4 + bx);
        }
    return value;
}

std::optional<QString> runSinks(const QStringList &arguments)
{
    QProcess process;
    process.setProcessChannelMode(QProcess::ForwardedErrorChannel);
    process.start(qEnvironmentVariable("HIKARI_AUDIO_REMOVAL"), arguments);
    if (!process.waitForFinished(60'000) || process.exitStatus() != QProcess::NormalExit || process.exitCode() != 0)
        return std::nullopt;
    return QString::fromUtf8(process.readAllStandardOutput()).trimmed();
}

struct ShownFrames : hikari::application::PresenterPort {
    explicit ShownFrames(const hikari::application::VideoSession &video) : video(video) {}
    const hikari::application::VideoSession &video;
    QList<int> playing;
    void present(hikari::application::Presentation p, Done done) override
    {
        if (p.frame && p.frame->index < 0)
            playing.push_back(video.currentFrame().value_or(-1));
        done({p.generation, hikari::application::PresentOutcome::Accepted,
              hikari::application::PresentStage::Rendered, {}});
    }
};

std::int64_t cfrStartUs(int index)
{
    return static_cast<std::int64_t>(index) * 1'001'000'000 / 24'000;
}
const std::int64_t kSlowSeekUs = cfrStartUs(575);

std::int64_t vfrStartUs(int index)
{
    std::int64_t ms = 0;
    for (int i = 0; i < index; ++i)
        ms += 30 + 20 * (i % 3);
    return ms * 1000;
}

}

class GeneralPlayerTests : public QObject {
    Q_OBJECT

    std::optional<MediaDescription> open(QtGeneralPlayer &player, const char *kind)
    {
        return openPath(player, fixture(kind));
    }

    std::optional<MediaDescription> openPath(QtGeneralPlayer &player, const std::string &path)
    {
        std::optional<std::expected<MediaDescription, PlayerError>> result;
        player.open(path, [&](auto r) { result = std::move(r); });
        if (!QTest::qWaitFor([&] { return result.has_value(); }, 10'000) || !*result)
            return std::nullopt;
        return **result;
    }

    std::pair<std::optional<SeekResult>, int> seek(QtGeneralPlayer &player, std::int64_t us)
    {
        int index = -1;
        auto connection = connect(&player, &QtGeneralPlayer::frameDelivered, this,
                                  [&](const QVideoFrame &f) { if (index < 0) index = barcode(f); });
        std::optional<std::expected<SeekResult, PlayerError>> result;
        player.seek(us, [&](auto r) { result = std::move(r); });
        const bool arrived = QTest::qWaitFor([&] { return result.has_value() && index >= 0; }, 10'000);
        Q_UNUSED(arrived);
        disconnect(connection);
        if (!result || !*result)
            return {std::nullopt, index};
        return {**result, index};
    }

    void pauseOnFirstFrame(QtGeneralPlayer &player)
    {
        const auto before = player.deliveredFrames();
        player.pause();
        QVERIFY(QTest::qWaitFor([&] { return player.deliveredFrames() > before; }, 10'000));
    }

private slots:
    void opensWithDurationTracksAndSeekability()
    {
        QtGeneralPlayer player(false);
        const auto d = open(player, "cfr");
        QVERIFY(d);
        QVERIFY(d->durationUs);
        QVERIFY2(std::abs(*d->durationUs - 2'002'000) <= 42'000, qPrintable(QString::number(*d->durationUs)));
        QVERIFY(d->seekable);
        QCOMPARE(d->videoTracks.size(), 1u);
        QCOMPARE(d->audioTracks.size(), 0u);
        QVERIFY(!d->audioOutput);
        QCOMPARE(d->generation, player.generation());
    }

    void unknownDurationIsReported()
    {
        QtGeneralPlayer player(false);
        const auto d = open(player, "unknown");
        QVERIFY(d);
        QVERIFY2(!d->durationUs, qPrintable(QString::number(d->durationUs.value_or(0))));
    }

    void tracksAreListedAndSelectable()
    {
        QtGeneralPlayer player(false);
        const auto d = open(player, "tracks");
        QVERIFY(d);
        QCOMPARE(d->audioTracks.size(), 2u);
        QCOMPARE(d->audioTracks[0].language, std::string("eng"));
        QCOMPARE(d->audioTracks[1].language, std::string("jpn"));
        QCOMPARE(d->audioTracks[0].title, std::string("Main"));
        QCOMPARE(d->audioTracks[1].title, std::string("Commentary"));
        QCOMPARE(d->subtitleTracks.size(), 1u);
        QCOMPARE(d->subtitleTracks[0].language, std::string("eng"));
        QVERIFY(player.selectAudioTrack(1));
        QCOMPARE(player.description().activeAudio, 1);
        QVERIFY(!player.selectAudioTrack(2));
        QVERIFY(player.selectSubtitleTrack(-1));
        QCOMPARE(player.description().activeSubtitle, -1);
    }

    void subtitlesShowWhenSelectedAndStaySuppressedOtherwise()
    {
        for (const int track : {0, -1}) {
            QtGeneralPlayer player(false);
            QVERIFY(open(player, "tracks"));
            QVERIFY(player.selectSubtitleTrack(track));
            QStringList texts;
            connect(&player, &QtGeneralPlayer::subtitleTextChanged, this, [&](const QString &t) {
                if (!t.isEmpty())
                    texts << t;
            });
            player.play();
            QVERIFY(QTest::qWaitFor(
                [&] { return player.mediaStatus() == hikari::application::MediaStatus::EndOfMedia; }, 15'000));
            if (track == 0)
                QCOMPARE(texts, QStringList{QStringLiteral("Hello")});
            else
                QVERIFY2(texts.isEmpty(), qPrintable(texts.join(QLatin1Char('|'))));
        }
    }

    void seekReportsRequestedAndDeliveredFrames_data()
    {
        QTest::addColumn<QString>("kind");
        QTest::addColumn<qint64>("requestedUs");
        QTest::newRow("cfr 1000 ms") << QStringLiteral("cfr") << qint64(1'000'000);
        QTest::newRow("cfr 1500 ms") << QStringLiteral("cfr") << qint64(1'500'000);
        QTest::newRow("cfr back to 200 ms") << QStringLiteral("cfr") << qint64(200'000);
        QTest::newRow("vfr 1035 ms") << QStringLiteral("vfr") << qint64(1'035'000);
        QTest::newRow("bframes 1000 ms") << QStringLiteral("bframes") << qint64(1'000'000);
    }

    void seekReportsRequestedAndDeliveredFrames()
    {
        QFETCH(QString, kind);
        QFETCH(qint64, requestedUs);
        QtGeneralPlayer player(false);
        QVERIFY(open(player, kind.toUtf8().constData()));
        pauseOnFirstFrame(player);
        const auto [result, index] = seek(player, requestedUs);
        QVERIFY(result);
        QVERIFY(index >= 0);
        QCOMPARE(result->requestedUs, requestedUs);
        const std::int64_t truth = kind == QLatin1String("vfr") ? vfrStartUs(index) : cfrStartUs(index);
        QVERIFY2(std::abs(result->deliveredStartUs - truth) <= 1000,
                 qPrintable(QStringLiteral("frame %1 reported at %2 us, starts at %3 us")
                                .arg(index)
                                .arg(result->deliveredStartUs)
                                .arg(truth)));
        // stderr: the Windows test logs keep it, QtTest's own output not always.
        std::fprintf(stderr, "seek observation %s: requested %lld us, delivered frame %d at %lld us (error %lld us)\n",
                     qPrintable(kind), static_cast<long long>(requestedUs), index,
                     static_cast<long long>(result->deliveredStartUs), static_cast<long long>(result->errorUs()));
        std::fflush(stderr);
        QVERIFY2(std::abs(result->errorUs()) <= 100'000, "within 100 ms of the request");
    }

    void webmPlaysFromASeekedTime_data()
    {
        QTest::addColumn<QString>("file");
        QTest::addColumn<bool>("variableRate");
        QTest::newRow("vp8 vorbis") << QStringLiteral("vp8-vorbis.webm") << false;
        QTest::newRow("vp9 opus") << QStringLiteral("vp9-opus.webm") << false;
        QTest::newRow("vp9 alpha") << QStringLiteral("vp9-alpha.webm") << false;
        QTest::newRow("vp9 vfr") << QStringLiteral("vp9-vfr.webm") << true;
    }

    void webmPlaysFromASeekedTime()
    {
        QFETCH(QString, file);
        QFETCH(bool, variableRate);
        QtGeneralPlayer player(false);
        const auto d = openPath(player, webm(file));
        QVERIFY(d);
        QCOMPARE(d->videoTracks.size(), 1u);
        const auto [result, index] = seek(player, 1'000'000);
        QVERIFY(result);
        QVERIFY(index >= 0);
        const std::int64_t truth = variableRate ? vfrStartUs(index) : std::int64_t(index) * 1'000'000 / 24;
        QVERIFY2(std::abs(result->deliveredStartUs - truth) <= 1000,
                 qPrintable(QStringLiteral("frame %1 reported at %2 us").arg(index).arg(result->deliveredStartUs)));
        QVERIFY2(std::abs(result->errorUs()) <= 100'000, "within 100 ms of the request");
        int last = index;
        auto connection = connect(&player, &QtGeneralPlayer::frameDelivered, this,
                                  [&](const QVideoFrame &f) { last = std::max(last, barcode(f)); });
        player.play();
        QVERIFY(QTest::qWaitFor([&] { return last >= index + 5; }, 10'000));
        disconnect(connection);
        player.stop();
    }

    void av1PlaysOrFailsWithoutAFrame()
    {
        QtGeneralPlayer player(false);
        player.setFrameDeadline(std::chrono::seconds(2));
        const auto d = openPath(player, webm(QStringLiteral("av1-opus.webm")));
        QVERIFY(d);
        QCOMPARE(d->videoTracks.at(0).codec, std::string("AV1"));
        std::optional<std::expected<SeekResult, PlayerError>> result;
        player.seek(1'000'000, [&](auto r) { result = std::move(r); });
        QVERIFY(QTest::qWaitFor([&] { return result.has_value(); }, 10'000));
        std::fprintf(stderr, "av1 playback observation: %s\n", *result ? "decoded" : "no video frame");
        std::fflush(stderr);
        if (!*result)
            QCOMPARE(result->error(), PlayerError::NoVideoFrame);
        else
            QVERIFY(std::abs(result->value().errorUs()) <= 100'000);
    }

    void aSlowFirstSeekIsNotTakenForAnUndecodableVideo()
    {
        QElapsedTimer clock;
        QtGeneralPlayer probe(false);
        QVERIFY(open(probe, "slowseek"));
        clock.start();
        pauseOnFirstFrame(probe);
        const qint64 opening = clock.restart();
        QVERIFY(seek(probe, kSlowSeekUs).first);
        const qint64 sought = clock.elapsed();
        qInfo() << "opening frame" << opening << "ms, seek" << sought << "ms";
        if (sought < 6 * opening)
            QSKIP("this machine decodes the long GOP too fast to tell a slow seek from a missed deadline");
        QtGeneralPlayer player(false);
        QVERIFY(open(player, "slowseek"));
        player.setFrameDeadline(std::chrono::milliseconds(sought / 2));
        std::optional<std::expected<SeekResult, PlayerError>> result;
        player.seek(kSlowSeekUs, [&](auto r) { result = std::move(r); });
        QVERIFY(QTest::qWaitFor([&] { return result.has_value(); }, 20'000));
        QVERIFY2(*result, "NoVideoFrame");
        QVERIFY2(std::abs(result->value().errorUs()) <= 100'000, qPrintable(QString::number(result->value().errorUs())));
    }

    void aPlayerThatDecodedAFrameNeverReportsNoVideoFrame()
    {
        QtGeneralPlayer player(false);
        QVERIFY(open(player, "cfr"));
        pauseOnFirstFrame(player);
        player.setFrameDeadline(std::chrono::milliseconds(50));
        std::optional<std::expected<SeekResult, PlayerError>> result;
        player.seek(60'000'000, [&](auto r) { result = std::move(r); });
        QTest::qWait(500);
        QVERIFY(!result || *result || result->error() != PlayerError::NoVideoFrame);
    }

    void aSeekRightAfterTheLoadIsWherePlaybackStarts_data()
    {
        QTest::addColumn<QString>("kind");
        QTest::addColumn<bool>("sound");
        QTest::newRow("no audio") << QStringLiteral("long") << false;
        QTest::newRow("audio") << QStringLiteral("longaudio") << true;
    }

    void aSeekRightAfterTheLoadIsWherePlaybackStarts()
    {
        QFETCH(QString, kind);
        QFETCH(bool, sound);
        FfmsIndexedSource source(QStringLiteral(HIKARI_MEDIA_HELPER));
        hikari::backends::LibassRenderer renderer;
        QtGeneralPlayer player(sound);
        hikari::application::VideoSession video(source, renderer);
        video.setFrameWorker([this](std::function<void()> task) {
            QMetaObject::invokeMethod(this, std::move(task), Qt::QueuedConnection);
        });
        video.setGeneralPlayer(&player);
        connect(&player, &QtGeneralPlayer::frameDelivered, this, [&](const QVideoFrame &frame) {
            video.submitGeneralFrame(frame.startTime(), std::nullopt,
                                     [frame](hikari::application::FramePool &pool) {
                                         auto out = pool.acquire();
                                         return hikari::backends::videoFrameToBgra(frame, *out, std::nullopt)
                                                    ? out
                                                    : nullptr;
                                     });
        });
        ShownFrames presenter(video);
        video.setPresenter(&presenter);
        const auto target = hikari::core::DocumentTime(10'000'000);
        bool sought = false;
        video.setObserver([&] {
            if (!sought && video.state() == hikari::application::VideoSession::State::Ready) {
                sought = true;
                video.seekTo(target);
            }
        });
        video.open(fixture(kind.toUtf8().constData()));
        QVERIFY(QTest::qWaitFor([&] { return sought; }, 20'000));
        const auto frame = video.frameAtOrAfter(target);
        QVERIFY(frame);
        QVERIFY(QTest::qWaitFor([&] { return video.reportedFrame() == frame; }, 10'000));
        QVERIFY(video.play());
        QVERIFY(QTest::qWaitFor([&] { return presenter.playing.size() >= 5; }, 10'000));
        video.pause();
        qInfo() << "first player frames" << presenter.playing;
        QVERIFY2(std::abs(presenter.playing.front() - *frame) <= 1,
                 qPrintable(QStringLiteral("playback started at frame %1, the seek was to %2")
                                .arg(presenter.playing.front())
                                .arg(*frame)));
    }

    void aSeekOnlyPassesTheSoughtFrames_data()
    {
        QTest::addColumn<bool>("paused");
        QTest::newRow("while playing") << false;
        QTest::newRow("after a pause") << true;
    }

    void aSeekOnlyPassesTheSoughtFrames()
    {
        QFETCH(bool, paused);
        QtGeneralPlayer player(false);
        QVERIFY(open(player, "long"));
        player.play();
        QVERIFY(QTest::qWaitFor([&] { return player.deliveredFrames() > 5; }, 10'000));
        if (paused) {
            player.pause();
            QTest::qWait(200);
        }
        const std::int64_t target = cfrStartUs(240);
        QList<qint64> after;
        auto connection = connect(&player, &QtGeneralPlayer::frameDelivered, this,
                                  [&](const QVideoFrame &f) { after.push_back(f.startTime()); });
        std::optional<std::expected<SeekResult, PlayerError>> sought;
        player.seek(target, [&](auto r) { sought = std::move(r); });
        if (paused) {
            QVERIFY(QTest::qWaitFor([&] { return sought.has_value(); }, 10'000));
            player.play();
        }
        QVERIFY(QTest::qWaitFor([&] { return sought.has_value() && after.size() >= 3; }, 10'000));
        disconnect(connection);
        player.pause();
        QVERIFY(sought->has_value());
        const std::int64_t frame = cfrStartUs(1);
        QVERIFY2((*sought)->deliveredStartUs >= target - frame && (*sought)->deliveredStartUs <= target + 500'000,
                 qPrintable(QString::number((*sought)->deliveredStartUs)));
        QVERIFY2(after.front() >= target - frame, qPrintable(QDebug::toString(after)));
    }

    void clockIsAnEstimateOnlyWhilePlaying()
    {
        QtGeneralPlayer player(false);
        QVERIFY(open(player, "cfr"));
        QVERIFY(!player.clock().valid);
        player.play();
        QVERIFY(QTest::qWaitFor([&] { return player.clock().valid; }, 10'000));
        const auto playing = player.clock();
        QVERIFY(playing.uncertaintyUs > 0);
        QCOMPARE(playing.rate, 1.0);
        player.pause();
        QVERIFY(!player.clock().valid);
        std::optional<std::expected<SeekResult, PlayerError>> seeked;
        player.seek(500'000, [&](auto r) { seeked = std::move(r); });
        QVERIFY(QTest::qWaitFor([&] { return seeked.has_value(); }, 10'000));
        player.play();
        QVERIFY(QTest::qWaitFor([&] { return player.clock().valid; }, 10'000));
        QVERIFY(player.clock().epoch > playing.epoch);
    }

    void replacedRequestsResolveStale()
    {
        QtGeneralPlayer player(false);
        std::optional<std::expected<MediaDescription, PlayerError>> first, second;
        player.open(fixture("cfr"), [&](auto r) { first = std::move(r); });
        player.open(fixture("vfr"), [&](auto r) { second = std::move(r); });
        QVERIFY(QTest::qWaitFor([&] { return first.has_value() && second.has_value(); }, 10'000));
        QCOMPARE(first->error(), PlayerError::Stale);
        QVERIFY(second->has_value());
        std::optional<std::expected<SeekResult, PlayerError>> a, b;
        pauseOnFirstFrame(player);
        player.seek(300'000, [&](auto r) { a = std::move(r); });
        player.seek(900'000, [&](auto r) { b = std::move(r); });
        QVERIFY(QTest::qWaitFor([&] { return a.has_value() && b.has_value(); }, 10'000));
        QCOMPARE(a->error(), PlayerError::Stale);
        QVERIFY(b->has_value());
    }

    void tenBitFramesAreConverted()
    {
        QtGeneralPlayer player(false);
        QVERIFY(open(player, "yuv10"));
        pauseOnFirstFrame(player);
        QVideoFrame delivered;
        auto connection = connect(&player, &QtGeneralPlayer::frameDelivered, this,
                                  [&](const QVideoFrame &f) { delivered = f; });
        std::optional<std::expected<SeekResult, PlayerError>> seeked;
        player.seek(cfrStartUs(13), [&](auto r) { seeked = std::move(r); });
        QVERIFY(QTest::qWaitFor([&] { return seeked.has_value() && delivered.isValid(); }, 10'000));
        disconnect(connection);
        QVERIFY(seeked->has_value());
        qInfo() << "10-bit fixture pixel format" << delivered.pixelFormat();
        hikari::application::IndexedFrame bgra;
        QVERIFY(hikari::backends::videoFrameToBgra(delivered, bgra));
        QCOMPARE(bgra.width, 320);
        QCOMPARE(bgra.height, 240);
        // The player may land on the frame before the requested one.
        const int index = static_cast<int>(std::llround((*seeked)->deliveredStartUs * 24'000.0 / 1'001'000'000.0));
        QVERIFY2(index == 12 || index == 13, qPrintable(QString::number(index)));
        QCOMPARE(barcode(bgra), index);
        const auto *pixels = reinterpret_cast<const std::uint8_t *>(bgra.bgra.data());
        const int row = bgra.height / 8;
        const auto *white = pixels + row * bgra.stride + (5 * bgra.width / 8) * 4;
        const auto *black = pixels + row * bgra.stride + (3 * bgra.width / 8) * 4;
        QCOMPARE(int(white[0]), 255);
        QCOMPARE(int(white[1]), 255);
        QCOMPARE(int(white[2]), 255);
        QCOMPARE(int(black[0]), 0);
        QCOMPARE(int(black[3]), 255);
    }

    void framesDoNotBacklogWhileTheGuiThreadIsBusy()
    {
        QtGeneralPlayer player(false);
        QVERIFY(open(player, "longgop"));
        player.play();
        QVERIFY(QTest::qWaitFor([&] { return player.deliveredFrames() > 2; }, 10'000));
        std::this_thread::sleep_for(std::chrono::milliseconds(600));
        const auto received = player.receivedFrames();
        const auto before = player.deliveredFrames();
        QCoreApplication::processEvents();
        const auto after = player.deliveredFrames();
        player.pause();
        qInfo() << "received" << received << "superseded" << player.supersededFrames() << "delivered after the stall"
                << after - before;
        QVERIFY2(after - before <= 1, qPrintable(QString::number(after - before)));
        if (received > before + 1)
            QVERIFY(player.supersededFrames() > 0);
    }

    void missingFilesFailExplicitly()
    {
        QtGeneralPlayer player(false);
        std::optional<std::expected<MediaDescription, PlayerError>> result;
        player.open(fixture("no-such-file"), [&](auto r) { result = std::move(r); });
        QVERIFY(QTest::qWaitFor([&] { return result.has_value(); }, 10'000));
        QVERIFY(!result->has_value());
        std::optional<std::expected<SeekResult, PlayerError>> seeked;
        player.seek(0, [&](auto r) { seeked = std::move(r); });
        QVERIFY(seeked && !seeked->has_value());
    }

    void outputDeviceFollowsTheRequest()
    {
        QtGeneralPlayer silent(false);
        silent.setOutputDevice("");
        QCOMPARE(silent.outputDeviceId(), std::string());
        QtGeneralPlayer player(true);
        player.setOutputDevice("no-such-device");
        QCOMPARE(player.outputDeviceRequest(), std::string("no-such-device"));
        QVERIFY(!player.backendLoaded());
        QCOMPARE(player.outputDeviceId(), std::string());
        player.play();
        QVERIFY(player.backendLoaded());
        const auto outputs = QMediaDevices::audioOutputs();
        if (outputs.isEmpty()) {
            QCOMPARE(player.outputDeviceId(), std::string());
            QSKIP("no audio output device on this host: the request is kept, there is nothing to move");
        }
        const std::string defaultId = QMediaDevices::defaultAudioOutput().id().toStdString();
        QCOMPARE(player.outputDeviceId(), defaultId);
        for (const QAudioDevice &device : outputs) {
            player.setOutputDevice(device.id().toStdString());
            QCOMPARE(player.outputDeviceId(), device.id().toStdString());
        }
        player.setOutputDevice("");
        QCOMPARE(player.outputDeviceId(), defaultId);
    }

    void playbackFollowsTheRouteWhenItsDeviceGoesAway_data()
    {
        QTest::addColumn<bool>("picked");
        QTest::newRow("system default") << false;
        QTest::newRow("picked device") << true;
    }

    void playbackFollowsTheRouteWhenItsDeviceGoesAway()
    {
        if (qEnvironmentVariableIsEmpty("HIKARI_AUDIO_REMOVAL"))
            QSKIP("HIKARI_AUDIO_REMOVAL is unset: tools/audio-removal sets it where the playing device can be removed: a container, or winix");
        QFETCH(bool, picked);
        const auto media = runSinks({QStringLiteral("media")});
        QVERIFY(media);
        QtAudioDevices devices;
        QtGeneralPlayer player(true);
        std::string chosen;
        if (picked) {
            const auto pick = runSinks({QStringLiteral("pick")});
            QVERIFY(pick);
            for (const QAudioDevice &device : QMediaDevices::audioOutputs())
                if (QString::fromUtf8(device.id()).compare(*pick, Qt::CaseInsensitive) == 0)
                    chosen = device.id().toStdString();
            QVERIFY2(!chosen.empty(), qPrintable(*pick));
        }
        AudioOutputRouting routing(devices, [&] { return chosen; },
                                   [&](const OutputRoute &route) { player.setOutputDevice(route.id); });
        player.setOutputDevice(routing.route().id);
        const OutputRoute first = routing.route();
        QVERIFY(!first.id.empty());
        std::optional<std::expected<MediaDescription, PlayerError>> opened;
        player.open(media->toStdString(), [&](auto r) { opened = std::move(r); });
        QVERIFY(QTest::qWaitFor([&] { return opened.has_value(); }, 10'000));
        QVERIFY(opened->has_value());
        player.play();
        const auto heard = [&](const std::string &id) { return runSinks({QStringLiteral("heard"), QString::fromStdString(id)}).has_value(); };
        QVERIFY(QTest::qWaitFor([&] { return player.clock().valid && player.clock().mediaUs > 1'000'000; }, 10'000));
        QVERIFY2(heard(first.id), first.id.c_str());

        const std::int64_t beforeUs = player.clock().mediaUs;
        const auto streams = runSinks({QStringLiteral("remove"), QString::fromStdString(first.id)});
        QVERIFY(streams);
        QVERIFY2(QTest::qWaitFor([&] { return !routing.route().id.empty() && routing.route().id != first.id; }, 10'000),
                 "the route moves off the removed device");
        const OutputRoute next = routing.route();
        QVERIFY(next.systemDefault);
        QVERIFY2(QTest::qWaitFor([&] { return heard(next.id); }, 10'000), next.id.c_str());
        QCOMPARE(player.outputDeviceId(), next.id);
        QCOMPARE(player.playbackState(), hikari::application::PlaybackState::Playing);
        QVERIFY(player.clock().mediaUs > beforeUs);
        std::fprintf(stderr, "audio removal: %s -> %s, before %lld us, now %lld us, streams %s\n", first.id.c_str(),
                     next.id.c_str(), static_cast<long long>(beforeUs), static_cast<long long>(player.clock().mediaUs),
                     qPrintable(*streams));
    }

    void chaptersComeFromTheMediaHelper()
    {
        FfmsIndexedSource source(QStringLiteral(HIKARI_MEDIA_HELPER));
        std::optional<std::expected<std::vector<Chapter>, PlayerError>> tracks, plain, missing;
        source.chapters(fixture("tracks"), [&](auto r) { tracks = std::move(r); });
        QVERIFY(QTest::qWaitFor([&] { return tracks.has_value(); }, 10'000));
        QVERIFY(tracks->has_value());
        QCOMPARE((*tracks)->size(), 2u);
        QCOMPARE((**tracks)[0].title, std::string("Opening"));
        QCOMPARE((**tracks)[0].startUs, 0);
        QCOMPARE((**tracks)[0].endUs, 1'000'000);
        QCOMPARE((**tracks)[1].title, std::string("Second"));
        QCOMPARE((**tracks)[1].startUs, 1'000'000);
        source.chapters(fixture("cfr"), [&](auto r) { plain = std::move(r); });
        QVERIFY(QTest::qWaitFor([&] { return plain.has_value(); }, 10'000));
        QVERIFY(plain->has_value() && (*plain)->empty());
        source.chapters(fixture("no-such-file"), [&](auto r) { missing = std::move(r); });
        QVERIFY(QTest::qWaitFor([&] { return missing.has_value(); }, 10'000));
        QVERIFY(!missing->has_value());
    }
};

QTEST_MAIN(GeneralPlayerTests)
#include "general_player_tests.moc"
