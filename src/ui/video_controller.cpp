#include "video_controller.h"
#include "freed_memory.h"

#include "video_presenter.h"

#include "hikari/application/jump_target.h"
#include "hikari/application/subtitle_boundary.h"
#include "hikari/application/video_details.h"
#include "hikari/application/video_fullscreen.h"

#include <QCoreApplication>
#include <QDir>
#include <QFileInfo>
#include <QPointer>
#include <QVariantMap>

#include <algorithm>
#include <chrono>

namespace hikari::ui {

using application::SourceError;
using application::VideoSession;

namespace {

QString reasonOf(std::optional<SourceError> e)
{
    switch (e.value_or(SourceError::BackendFailure)) {
    case SourceError::InvalidInput: return QCoreApplication::translate("HikariSub.Video", "the file could not be read");
    case SourceError::Unsupported: return QCoreApplication::translate("HikariSub.Video", "the file has no usable video track");
    case SourceError::HelperLost: return QCoreApplication::translate("HikariSub.Video", "the media helper ended");
    case SourceError::MissingDependency: return QCoreApplication::translate("HikariSub.Video", "a media component is missing");
    default: return QCoreApplication::translate("HikariSub.Video", "the video could not be opened");
    }
}

QString clock(std::int64_t us)
{
    const std::int64_t cs = us / 10'000;
    return QStringLiteral("%1:%2:%3.%4")
        .arg(cs / 360'000)
        .arg(cs / 6'000 % 60, 2, 10, QLatin1Char('0'))
        .arg(cs / 100 % 60, 2, 10, QLatin1Char('0'))
        .arg(cs % 100, 2, 10, QLatin1Char('0'));
}

}

VideoController::VideoController(application::IndexedSourcePort &source, application::SubtitleRendererPort &renderer,
                                 QObject *parent)
    : QObject(parent), m_session(source, renderer)
{
    m_session.setObserver([this] { sessionChanged(); });
    m_session.setProgressObserver([this] { emit indexingProgressChanged(); });
    m_textsTimer = new QTimer(this);
    m_textsTimer->setSingleShot(true);
    m_textsTimer->setInterval(100);
    connect(m_textsTimer, &QTimer::timeout, this, &VideoController::textsChanged);
    m_seekTimer = new QTimer(this);
    m_seekTimer->setSingleShot(true);
    m_seekTimer->setTimerType(Qt::PreciseTimer);
    connect(m_seekTimer, &QTimer::timeout, this, &VideoController::seekBarTimer);
    connect(this, &VideoController::changed, this, &VideoController::textsMayChange);
}

void VideoController::setMediaInfo(application::DisplayAudioPort *tracks, application::ChapterPort *chapters)
{
    m_trackPort = tracks;
    m_chapterPort = chapters;
}

void VideoController::sessionChanged()
{
    const bool ready = m_session.state() == VideoSession::State::Ready;
    const std::string path = ready ? m_session.path() : std::string();
    if (path != m_mediaInfoPath) {
        m_mediaInfoPath = path;
        m_trackInfo.clear();
        m_chapters.clear();
        m_prevChapter = -1;
        if (ready && !m_session.dummy()) {
            const std::weak_ptr<bool> alive = m_alive;
            if (m_trackPort)
                m_trackPort->probe(path, [this, alive, path](std::expected<application::MediaProbe, application::AudioFailure> probe) {
                    if (alive.expired() || path != m_mediaInfoPath || !probe)
                        return;
                    m_trackInfo = std::move(probe->audio);
                    emit changed();
                });
            if (m_chapterPort)
                m_chapterPort->chapters(path, [this, alive, path](std::expected<std::vector<application::Chapter>, application::PlayerError> list) {
                    if (alive.expired() || path != m_mediaInfoPath || !list)
                        return;
                    m_chapters = std::move(*list);
                    emit changed();
                });
        }
    }
    emit changed();
    emit indexingProgressChanged();
}

void VideoController::textsMayChange()
{
    if (m_session.playing() && m_session.playEpoch() == m_textsEpoch) {
        if (!m_textsTimer->isActive())
            m_textsTimer->start();
        return;
    }
    textsNow();
}

void VideoController::textsNow()
{
    m_textsEpoch = m_session.playEpoch();
    m_textsTimer->stop();
    emit textsChanged();
}

double VideoController::indexingProgress() const
{
    const auto p = m_session.indexingProgress();
    if (!indexing() || !p || p->second <= 0)
        return -1;
    return std::clamp(static_cast<double>(p->first) / static_cast<double>(p->second), 0.0, 1.0);
}

void VideoController::cancelIndexing()
{
    ++m_openRequest;
    m_session.cancelOpen();
    emit changed();
}

bool VideoController::reloadVideo()
{
    if (!hasVideo() || m_session.dummy())
        return false;
    const auto frame = m_session.reportedFrame();
    open(QString::fromStdString(m_session.path()), frame ? m_session.frameStart(*frame) : std::nullopt);
    emit changed();
    return true;
}

bool VideoController::unloadVideo()
{
    if (m_session.state() == VideoSession::State::Closed)
        return false;
    ++m_openRequest;
    m_session.close();
    emit changed();
    emit unloaded();
    freed_memory::returnSoon();
    return true;
}

QVariantList VideoController::streams() const
{
    QVariantList rows;
    const auto &tracks = m_session.audioTracks();
    const int playing = m_session.playbackAudioTrack();
    for (std::size_t i = 0; i < tracks.size(); ++i) {
        application::AudioTrack info;
        info.index = tracks[i];
        for (const auto &t : m_trackInfo)
            if (t.index == tracks[i])
                info = t;
        rows << QVariantMap{{QStringLiteral("label"), QString::fromStdString(application::audioStreamLabel(info))},
                            {QStringLiteral("checked"), static_cast<int>(i) == playing}};
    }
    return rows;
}

bool VideoController::selectStream(int index)
{
    return m_session.selectPlaybackAudioTrack(index);
}

std::vector<int> VideoController::chapterStarts() const
{
    std::vector<int> starts;
    starts.reserve(m_chapters.size());
    for (const auto &c : m_chapters)
        starts.push_back(static_cast<int>(c.startUs / 1000));
    return starts;
}

QVariantList VideoController::chapters() const
{
    QVariantList rows;
    const auto starts = chapterStarts();
    const int current = application::currentChapter(starts, m_session.tell());
    for (std::size_t j = 0; j < m_chapters.size(); ++j) {
        const int ms = std::max(0, starts[j]);
        const QString time = QStringLiteral("%1:%2:%3.%4")
                                 .arg(ms / 3600000)
                                 .arg(ms / 60000 % 60, 2, 10, QLatin1Char('0'))
                                 .arg(ms / 1000 % 60, 2, 10, QLatin1Char('0'))
                                 .arg(ms / 10 % 100, 2, 10, QLatin1Char('0'));
        rows << QVariantMap{{QStringLiteral("label"), QString::fromStdString(m_chapters[j].title)},
                            {QStringLiteral("time"), time},
                            {QStringLiteral("checked"), static_cast<int>(j) == current}};
    }
    return rows;
}

bool VideoController::seekChapter(int index)
{
    if (!hasVideo() || index < 0 || index >= chapterCount())
        return false;
    return m_session.seekToMs(chapterStarts()[static_cast<std::size_t>(index)]);
}

bool VideoController::nextChapter()
{
    if (!hasVideo())
        return false;
    const auto starts = chapterStarts();
    const auto jj = application::nextChapter(starts, m_session.tell(), m_prevChapter);
    return jj && m_session.seekToMs(starts[static_cast<std::size_t>(*jj)]);
}

bool VideoController::previousChapter()
{
    if (!hasVideo())
        return false;
    const auto starts = chapterStarts();
    const auto jj = application::previousChapter(starts, m_session.tell(), m_prevChapter);
    return jj && m_session.seekToMs(starts[static_cast<std::size_t>(*jj)]);
}

void VideoController::resetForTarget()
{
    ++m_openRequest;
    m_session.close();
    m_offer.clear();
    m_offerApplyToAll = false;
    emit changed();
}

void VideoController::setOffer(const QString &text, const QString &associatedLabel, const QString &directoryLabel)
{
    m_offer = text;
    m_offerAssociated = associatedLabel;
    m_offerDirectory = directoryLabel;
    m_offerApplyToAll = false;
    emit changed();
}

void VideoController::withdrawOffer()
{
    m_offer.clear();
    emit changed();
}

void VideoController::setOfferApplyToAll(bool on)
{
    if (m_offerApplyToAll == on)
        return;
    m_offerApplyToAll = on;
    emit changed();
}

QString VideoController::status() const
{
    switch (m_session.state()) {
    case VideoSession::State::Closed: return QCoreApplication::translate("HikariSub.Video", "No video open");
    case VideoSession::State::Opening:
        if (m_session.dummy())
            return QCoreApplication::translate("HikariSub.Video", "Opening dummy video…");
        return QCoreApplication::translate("HikariSub.Video", "Indexing %1…")
                   .arg(QFileInfo(QString::fromStdString(m_session.path())).fileName());
    case VideoSession::State::Failed:
        return QCoreApplication::translate("HikariSub.Video", "Video unavailable: %1").arg(reasonOf(m_session.error()));
    case VideoSession::State::Ready: break;
    }
    const int f = frame();
    const auto start = m_session.frameStart(f);
    if (!start)
        return QCoreApplication::translate("HikariSub.Video", "Frame %1 of %2").arg(f).arg(frameCount());
    return QCoreApplication::translate("HikariSub.Video", "Frame %1 of %2 · %3").arg(f).arg(frameCount()).arg(clock(start->microseconds()));
}

int VideoController::timeMs() const
{
    const auto start = m_session.frameStart(frame());
    return start ? int(start->microseconds() / 1000) : -1;
}

void VideoController::attachPresenter(QObject *presenter)
{
    if (m_presenter)
        disconnect(m_presenter, nullptr, this, nullptr);
    m_presenter = qobject_cast<VideoPresenter *>(presenter);
    if (m_presenter) {
        connect(m_presenter, &VideoPresenter::screenSizeChanged, this, &VideoController::followScreenSize);
        connect(m_presenter, &QObject::destroyed, this, [this] { attachPresenter(nullptr); });
    }
    m_session.setPresenter(m_presenter);
    followScreenSize();
}

void VideoController::setSubtitlesAtScreenSize(bool on)
{
    m_screenSizeSubtitles = on;
    followScreenSize();
}

void VideoController::followScreenSize()
{
    const QSize size = m_presenter ? m_presenter->screenSize() : QSize();
    if (m_screenSizeSubtitles && !size.isEmpty()) {
        const QRect v = m_presenter->visibleScreenRect();
        m_session.setScreenSize(
            application::ScreenView{size.width(), size.height(), {v.x(), v.y(), v.width(), v.height()}});
    } else
        m_session.setScreenSize(std::nullopt);
}

void VideoController::answer(int answer)
{
    if (m_offer.isEmpty())
        return;
    const bool all = m_offerApplyToAll;
    m_offer.clear();
    emit changed();
    emit offerAnswered(answer, all);
}

void VideoController::loadAssociated()
{
    answer(0);
}

void VideoController::loadFromDirectory()
{
    answer(1);
}

void VideoController::dismissOffer()
{
    answer(2);
}

void VideoController::openVideo(const QString &path)
{
    if (m_beforeOpen)
        m_beforeOpen();
    const bool withdrawn = !m_offer.isEmpty();
    m_offer.clear();
    open(application::isDummyVideo(path.toStdString()) ? path : QDir::toNativeSeparators(path));
    emit changed();
    if (withdrawn)
        emit offerWithdrawn();
}

void VideoController::open(const QString &path, std::optional<core::DocumentTime> at)
{
    const std::uint64_t request = ++m_openRequest;
    m_requestedVideo = path;
    auto asVideo = [self = QPointer<VideoController>(this), request, path, at](application::IndexRequest index) {
        if (!self || request != self->m_openRequest)
            return;
        self->m_session.open(path.toStdString(), std::move(index));
        emit self->changed();
        if (at)
            self->m_session.seekTo(*at);
    };
    if (m_filter && !application::isDummyVideo(path.toStdString()))
        m_filter(path, std::move(asVideo));
    else
        asVideo({});
}

bool VideoController::stepFrames(int frames)
{
    return m_session.step(frames);
}

bool VideoController::play()
{
    const bool done = m_session.play();
    emit changed();
    return done;
}

bool VideoController::playActualLine()
{
    if (!m_lineTimes)
        return false;
    const bool done = m_session.playLine(static_cast<int>(m_lineTimes->first.microseconds() / 1000),
                                         static_cast<int>(m_lineTimes->second.microseconds() / 1000));
    emit changed();
    return done;
}

bool VideoController::loopRange(int startMs, int endMs)
{
    const bool done = m_session.playLine(startMs, endMs, true);
    emit changed();
    return done;
}

bool VideoController::pause()
{
    const bool done = m_session.pause();
    emit changed();
    return done;
}

bool VideoController::stop()
{
    const bool done = m_session.stop();
    emit changed();
    return done;
}

QString VideoController::timecode() const
{
    const auto shown = m_session.reportedFrame();
    const auto start = shown ? m_session.frameStart(*shown) : std::nullopt;
    return start ? QString::fromStdString(application::fullscreenTimecode(start->microseconds() / 1000)) : QString();
}

QVariantMap VideoController::lineDistance() const
{
    const auto shown = m_session.reportedFrame();
    const auto start = shown ? m_session.frameStart(*shown) : std::nullopt;
    if (!start || !m_lineTimes)
        return {};
    const std::int64_t ms = start->microseconds() / 1000;
    const auto centiseconds = [](core::DocumentTime t) { return t.microseconds() / 1000 / 10 * 10; };
    return {{QStringLiteral("frames"), *shown - m_session.frameAtOrAfter(m_lineTimes->first).value_or(0)},
            {QStringLiteral("fromStart"), qint64(ms - centiseconds(m_lineTimes->first))},
            {QStringLiteral("fromEnd"), qint64(ms - centiseconds(m_lineTimes->second))}};
}

bool VideoController::keyframeShown() const
{
    const auto shown = m_session.reportedFrame();
    return shown && m_session.isKeyframe(*shown);
}

bool VideoController::showFrameAt(int frame)
{
    if (!hasVideo())
        return false;
    return m_session.seekFrame(frame);
}

QVariantMap VideoController::jumpTarget(const QString &text) const
{
    const auto target = application::parseJumpTarget(text.toStdString());
    if (!target)
        return {};
    static constexpr const char *kKinds[] = {"time", "frame", "timeStep", "frameStep"};
    QVariantMap out{{QStringLiteral("kind"), QString::fromLatin1(kKinds[int(target->kind)])},
                    {QStringLiteral("value"), qint64(target->value)}};
    if (!hasVideo())
        return out;
    const auto timeOf = [this](std::int64_t frame) -> std::int64_t {
        const auto start = m_session.frameStart(int(frame));
        return start ? start->microseconds() / 1000 : 0;
    };
    const auto frameAt = [this, &timeOf](std::int64_t ms) -> std::int64_t {
        const auto time = core::DocumentTime::fromMilliseconds(ms);
        if (!time)
            return 0;
        const auto after = m_session.frameAtOrAfter(*time);
        if (!after)
            return frameCount() - 1;
        return *after > 0 && timeOf(*after) > ms ? *after - 1 : *after;
    };
    const application::JumpClock clock{frameCount(), m_session.reportedFrame().value_or(0), frameAt, timeOf};
    const std::int64_t frame = application::jumpFrame(*target, clock);
    out.insert(QStringLiteral("frame"), qint64(frame));
    out.insert(QStringLiteral("time"), qint64(timeOf(frame)));
    return out;
}

bool VideoController::jumpTo(const QString &text)
{
    const QVariantMap target = jumpTarget(text);
    if (target.isEmpty())
        return false;
    if (!target.contains(QStringLiteral("frame")))
        return true;
    if (playing())
        pause();
    showFrameAt(target.value(QStringLiteral("frame")).toInt());
    return true;
}

void VideoController::seekBarMoved(int frame, bool held)
{
    if (!held) {
        seekBarSeek(frame);
        return;
    }
    seekBarSeek(m_seekThrottle.move(frame, application::SeekThrottle::Clock::now()));
    seekBarTimer();
}

void VideoController::seekBarReleased()
{
    m_seekTimer->stop();
    seekBarSeek(m_seekThrottle.release(application::SeekThrottle::Clock::now()));
    textsNow();
}

void VideoController::seekBarSeek(std::optional<int> frame)
{
    if (!frame)
        return;
    showFrameAt(*frame);
    emit seekBarSought(*frame);
}

void VideoController::seekBarTimer()
{
    const auto now = application::SeekThrottle::Clock::now();
    seekBarSeek(m_seekThrottle.tick(now));
    const auto due = m_seekThrottle.due();
    if (!due) {
        m_seekTimer->stop();
        return;
    }
    const auto wait = std::chrono::ceil<std::chrono::milliseconds>(*due - now);
    m_seekTimer->start(static_cast<int>(std::max<std::chrono::milliseconds::rep>(wait.count(), 1)));
}

bool VideoController::seekBy(int ms)
{
    return m_session.seekBy(ms);
}

bool VideoController::goToLineStart()
{
    if (!hasVideo() || !m_lineTimes)
        return false;
    if (m_lineTimes->first.microseconds() <= 0)
        m_session.showFrame(0);
    else
        m_session.seekTo(m_lineTimes->first);
    return true;
}

bool VideoController::goToLineEnd()
{
    if (!hasVideo() || !m_lineTimes)
        return false;
    m_session.seekToEnd(m_lineTimes->second);
    return true;
}

int VideoController::boundaryInLine(int direction) const
{
    const auto from = m_session.currentFrame();
    if (!hasVideo() || !m_lineTimes || !from || direction == 0)
        return -1;
    const application::LineFrames line{m_session.frameAtOrAfter(m_lineTimes->first).value_or(frameCount() - 1),
                                       m_session.lastFrameBefore(m_lineTimes->second).value_or(0)};
    const auto target = direction > 0 ? application::nextBoundaryInLine(line, *from)
                                      : application::previousBoundaryInLine(line, *from);
    return target ? int(*target) : -1;
}

void VideoController::setActiveLineTimes(std::optional<std::pair<core::DocumentTime, core::DocumentTime>> times)
{
    if (times == m_lineTimes)
        return;
    m_lineTimes = times;
    emit changed();
}

namespace {

// "TV.709" as "BT.709, TV range".
QString matrixText(const std::string &name)
{
    if (name == "None")
        return QCoreApplication::translate("HikariSub.Video", "None");
    const auto dot = name.find('.');
    if (dot == std::string::npos)
        return QString::fromStdString(name);
    const std::string range = name.substr(0, dot), space = name.substr(dot + 1);
    const QString standard = space == "709"    ? QStringLiteral("BT.709")
                             : space == "601"  ? QStringLiteral("BT.601")
                             : space == "240M" ? QStringLiteral("SMPTE 240M")
                                               : QString::fromStdString(space);
    //: Video details: a colour matrix and its range, "BT.709, TV range"
    const QString full = range == "PC" ? QCoreApplication::translate("HikariSub.Video", "PC range")
                                       : QCoreApplication::translate("HikariSub.Video", "TV range");
    return QCoreApplication::translate("HikariSub.Video", "%1, %2").arg(standard, full);
}

}

QVariantMap VideoController::details() const
{
    const auto d = application::videoDetails(m_session);
    if (!d)
        return {};
    QVariantMap out;
    out[QStringLiteral("file")] = m_session.dummy() ? QCoreApplication::translate("HikariSub.Video", "Dummy video")
                                                    : QDir::toNativeSeparators(QString::fromStdString(d->path));
    out[QStringLiteral("resolution")] = d->aspect.num > 0
                                            ? QStringLiteral("%1 × %2 (%3:%4)")
                                                  .arg(d->width)
                                                  .arg(d->height)
                                                  .arg(d->aspect.num)
                                                  .arg(d->aspect.den)
                                            : QStringLiteral("%1 × %2").arg(d->width).arg(d->height);
    const QString decimal = QString::fromStdString(application::rateDecimal(d->fps));
    if (d->variableRate)
        out[QStringLiteral("frameRate")] = QCoreApplication::translate("HikariSub.Video", "Variable");
    else if (application::rateIsRounded(d->fps))
        out[QStringLiteral("frameRate")] = QCoreApplication::translate("HikariSub.Video", "%1 fps (%2/%3)")
                                               .arg(decimal)
                                               .arg(d->fps.num)
                                               .arg(d->fps.den);
    else
        out[QStringLiteral("frameRate")] = QCoreApplication::translate("HikariSub.Video", "%1 fps").arg(decimal);
    out[QStringLiteral("frameTimesReplaced")] = d->frameTimesReplaced;
    out[QStringLiteral("length")] = QCoreApplication::translate("HikariSub.Video", "%n frames (%1)", "", d->frames)
                                        .arg(QString::fromStdString(application::lengthText(d->lastFrameMs)));
    const auto &format = d->pixelFormat;
    const QString chroma = QString::fromStdString(application::chromaSubsampling(format));
    QString colourSpace;
    if (format.name.empty())
        colourSpace = QCoreApplication::translate("HikariSub.Video", "Unknown");
    else if (format.rgb)
        colourSpace = QCoreApplication::translate("HikariSub.Video", "RGB, %1-bit").arg(format.bitDepth);
    else if (format.components < 3)
        colourSpace = QCoreApplication::translate("HikariSub.Video", "Greyscale, %1-bit").arg(format.bitDepth);
    else if (chroma.isEmpty())
        colourSpace = QCoreApplication::translate("HikariSub.Video", "YUV, %1-bit").arg(format.bitDepth);
    else
        colourSpace =
            QCoreApplication::translate("HikariSub.Video", "YUV %1, %2-bit").arg(chroma).arg(format.bitDepth);
    out[QStringLiteral("colourSpace")] = colourSpace;
    out[QStringLiteral("pixelFormat")] = QString::fromStdString(format.name);
    out[QStringLiteral("matrix")] =
        d->tagged ? matrixText(d->matrix)
                  : QCoreApplication::translate("HikariSub.Video", "%1 (not tagged; guessed from the size)")
                        .arg(matrixText(d->matrix));
    out[QStringLiteral("scriptMatrix")] = d->scriptMatrix.empty() ? QString() : matrixText(d->scriptMatrix);
    return out;
}

}
