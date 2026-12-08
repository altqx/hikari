#include "hikari/application/video_session.h"

#include "hikari/application/video_sources.h"

#include <algorithm>
#include <utility>

namespace hikari::application {

VideoSession::VideoSession(IndexedSourcePort &source, SubtitleRendererPort &renderer)
    : m_source(source), m_renderer(renderer)
{
    setFrameWorker(nullptr);
}

void VideoSession::setFrameWorker(PlaybackPipeline::Post post)
{
    // MUST KILL: the old pipeline is reset first so its worker stops before the new one starts
    m_pipeline.reset();
    m_pipeline = std::make_unique<PlaybackPipeline>(m_renderer, std::move(post), [this](PlaybackPipeline::Output out) {
        if (out.still)
            showStill(std::move(out));
        else
            showGeneral(std::move(out));
    });
    m_pipeline->setSubtitles(m_subtitleSerial, m_hasSubtitles);
    m_pipeline->setScreenSize(m_screen);
    m_pipeline->setTimeMap(timeMap());
}

void VideoSession::setScreenSize(std::optional<ScreenView> size)
{
    if (size == m_screen)
        return;
    m_screen = size;
    m_pipeline->setScreenSize(size);
    if (m_playing || !m_hasSubtitles)
        return;
    if (m_stillFrame)
        return submitStill(m_stillFrame, m_stillUs);
    if (!m_shown)
        return;
    const auto start = m_overlayTime ? m_overlayTime : frameStart(m_shown->index);
    submitStill(m_shown, start ? std::optional(start->microseconds()) : std::nullopt);
}

void VideoSession::submitStill(std::shared_ptr<const IndexedFrame> frame, std::optional<std::int64_t> subtitleUs)
{
    m_stillFrame = frame;
    m_stillUs = subtitleUs;
    PlaybackPipeline::Input input;
    input.epoch = ++m_still;
    input.still = true;
    input.subtitleUs = m_hasSubtitles ? subtitleUs : std::nullopt;
    input.made = std::move(frame);
    m_pipeline->submit(std::move(input));
}

std::optional<LegacyColourMatrix::Input> VideoSession::playerColour() const
{
    if (m_state != State::Ready)
        return std::nullopt;
    if (m_inputMatrix)
        return m_inputMatrix;
    return LegacyColourMatrix::Input{m_colour.sourceColorSpace(), m_colour.sourceColorRange()};
}

std::optional<PlaybackPipeline::Counters> VideoSession::pipelineCounters() const
{
    return m_pipeline ? std::optional(m_pipeline->counters()) : std::nullopt;
}

void VideoSession::subtitlesChanged()
{
    ++m_subtitleSerial;
    if (m_pipeline)
        m_pipeline->setSubtitles(m_subtitleSerial, m_hasSubtitles);
}

void VideoSession::notify()
{
    if (m_observer)
        m_observer();
}

void VideoSession::setPresenter(PresenterPort *presenter)
{
    m_presenter = presenter;
    present();
}

void VideoSession::open(const std::string &path, IndexRequest index)
{
    // MUST KILL: close() clears m_pendingSeek, so open saves and restores it
    const auto pendingSeek = m_pendingSeek;
    close();
    m_pendingSeek = pendingSeek;
    m_openFailure.reset();
    m_path = path;
    m_state = State::Opening;
    const std::weak_ptr<bool> alive = m_alive;
    const int chosen = index.audioTrack;
    auto progress = [this, alive](std::int64_t done, std::int64_t total) {
        if (alive.expired() || m_state != State::Opening)
            return;
        if (m_progress && progressPermille(m_progress->first, m_progress->second) == progressPermille(done, total))
            return;
        m_progress = std::pair(done, total);
        if (m_progressObserver)
            m_progressObserver();
    };
    m_source.openIndexed(path, index, progress, [this, alive, chosen](std::expected<SourceTimeline, SourceError> opened) {
        if (alive.expired() || m_state != State::Opening)
            return;
        m_progress.reset();
        if (!opened) {
            m_openFailure = m_source.openFailure();
            if (opened.error() == SourceError::Cancelled) {
                close();
                return;
            }
            m_state = State::Failed;
            m_error = opened.error();
            return notify();
        }
        if (opened->generation != m_source.generation())
            return;
        m_streamStarts.clear();
        bool exact = opened->timeBaseDenominator > 0;
        for (const std::int64_t pts : opened->pts) {
            const auto us = core::mulDiv(pts, opened->timeBaseNumerator * 1'000'000, opened->timeBaseDenominator, 1,
                                         core::Rounding::Floor);
            exact = exact && us.has_value();
            m_streamStarts.emplace_back(us.value_or(0));
        }
        m_legacyFps = opened->fpsDenominator != 0 ? static_cast<float>(opened->fpsNumerator) /
                                                        static_cast<float>(opened->fpsDenominator)
                                                  : 0.f;
        if (!exact || m_streamStarts.empty()) {
            m_state = State::Failed;
            m_error = SourceError::Unsupported;
            m_streamStarts.clear();
            return notify();
        }
        m_streamTimeline = core::FrameTimeline::indexed(m_streamStarts);
        m_keyframes = opened->keyframes;
        m_videoKeyframes = opened->keyframes;
        m_hasAudio = opened->firstAudioTrack >= 0;
        m_audioTrack = chosen >= 0 ? chosen : opened->firstAudioTrack;
        const auto ordinal = std::find(opened->audioTracks.begin(), opened->audioTracks.end(), m_audioTrack);
        m_audioOrdinal = ordinal == opened->audioTracks.end() ? -1
                                                              : static_cast<int>(ordinal - opened->audioTracks.begin());
        m_audioTracks = opened->audioTracks;
        m_newIndex = opened->newIndex;
        m_indexHandoff = opened->handoffIndexFile;
        m_streamFps = opened->fpsDenominator > 0 ? static_cast<double>(opened->fpsNumerator) / static_cast<double>(opened->fpsDenominator) : 0;
        m_nominalFps = {opened->fpsNumerator, opened->fpsDenominator};
        m_pixelFormat = opened->pixelFormat;
        applyFrameTimes();
        m_geometry = {opened->width, opened->height, opened->sarNum, opened->sarDen};
        m_videoColour = {opened->colorSpace, opened->colorRange, opened->colorPrimaries, opened->transfer};
        m_state = State::Ready;
        m_inputMatrix.reset();
        if (const auto input = m_colour.open(opened->colorSpace, opened->colorRange, opened->width, opened->height,
                                             m_docMatrix))
            applyInputMatrix(*input, std::nullopt);
        notify();
        if (const auto seek = std::exchange(m_pendingSeek, std::nullopt))
            seekTo(*seek);
        else
            showFrame(m_requested.value_or(0));
    });
    notify();
}

void VideoSession::close()
{
    if (m_player && m_playing)
        m_player->stop();
    m_playing = false;
    m_stopped = false;
    m_playEndMs = 0;
    ++m_playEpoch;
    m_preparing = false;
    m_failedPath.clear();
    m_lastGeneralUs.reset();
    m_overlayTime.reset();
    if (m_state == State::Opening)
        m_source.cancelOpen();
    m_source.cancelReads();
    if (m_state != State::Closed)
        m_source.close();
    m_state = State::Closed;
    m_path.clear();
    m_error.reset();
    m_failedFrame.reset();
    m_starts.clear();
    m_streamStarts.clear();
    m_streamTimeline.reset();
    m_keyframes.clear();
    m_videoKeyframes.clear();
    m_hasAudio = false;
    m_audioTrack = -1;
    m_audioOrdinal = -1;
    m_audioTracks.clear();
    m_nominalFps = {0, 1};
    m_pixelFormat = {};
    m_progress.reset();
    m_newIndex = true;
    m_indexHandoff.clear();
    m_timeline.reset();
    m_requested.reset();
    m_pendingSeek.reset();
    m_shown.reset();
    m_overlay.reset();
    m_lastPresent.reset();
    ++m_request;
    ++m_still;
    m_stillFrame.reset();
    notify();
}

void VideoSession::setSubtitles(std::vector<std::byte> script)
{
    RenderSnapshot snapshot;
    snapshot.script = std::move(script);
    snapshot.fonts = m_fonts;
    ++m_subtitleUpdates;
    m_hasSubtitles = m_renderer.prepare(std::move(snapshot)).has_value();
    // MUST KILL: subtitlesChanged must follow prepare so worker renders use the new script
    subtitlesChanged();
    if (m_shown) {
        render();
        present();
    }
}

void VideoSession::setMatrix(std::string matrix)
{
    if (matrix == m_docMatrix)
        return;
    m_docMatrix = std::move(matrix);
    if (m_state != State::Ready)
        return; // the open takes it
    if (auto change = m_colour.set(m_docMatrix)) {
        applyInputMatrix(change->input, change);
        if (!m_playing && m_requested)
            showFrame(*m_requested);
    }
}

void VideoSession::applyInputMatrix(LegacyColourMatrix::Input input, std::optional<LegacyColourMatrix::Change> change)
{
    const std::weak_ptr<bool> alive = m_alive;
    const std::uint64_t generation = m_source.generation();
    const auto previous = std::exchange(m_inputMatrix, input);
    m_source.setInputMatrix(input.colorSpace, input.colorRange,
                            [this, alive, generation, change, previous](std::expected<void, SourceError> done) {
                                if (alive.expired() || done || generation != m_source.generation())
                                    return;
                                m_inputMatrix = previous;
                                if (change)
                                    m_colour.revert(*change);
                                if (m_log)
                                    m_log("Cannot change YCbCr matrix");
                                notify();
                            });
}

void VideoSession::closeSubtitles()
{
    m_hasSubtitles = false;
    subtitlesChanged();
    if (m_shown) {
        render();
        present();
    }
}

std::optional<core::DocumentTime> VideoSession::frameStart(int index) const
{
    if (index < 0 || index >= frameCount())
        return std::nullopt;
    return m_starts[static_cast<std::size_t>(index)];
}

std::optional<int> VideoSession::frameAtOrAfter(core::DocumentTime time) const
{
    const auto at = std::lower_bound(m_starts.begin(), m_starts.end(), time);
    if (at == m_starts.end())
        return std::nullopt;
    return static_cast<int>(at - m_starts.begin());
}

void VideoSession::seekTo(core::DocumentTime start)
{
    if (!m_timeline) {
        m_pendingSeek = start; // applied once the source is indexed
        return;
    }
    const auto frame = m_timeline->frameAtOrAfter(start);
    showFrame(frame ? static_cast<int>(frame->value()) : frameCount() - 1);
}

bool VideoSession::step(int frames)
{
    if (m_state != State::Ready || !m_requested || m_playing)
        return false;
    const int target = *m_requested + frames;
    if (target < 0 || target >= frameCount())
        return false;
    showFrame(target);
    return true;
}

void VideoSession::showFrame(int index)
{
    m_requested = index;
    m_failedFrame.reset();
    if (m_state != State::Ready || index < 0 || index >= frameCount())
        return notify();
    const std::uint64_t request = ++m_request;
    ++m_still;
    m_stillFrame.reset();
    const std::weak_ptr<bool> alive = m_alive;
    m_source.frame(index, [this, alive, request, index](std::expected<IndexedFrame, SourceError> frame) {
        if (alive.expired() || request != m_request)
            return;
        if (!frame) {
            if (frame.error() != SourceError::Stale && frame.error() != SourceError::Cancelled) {
                m_error = frame.error();
                m_failedFrame = index;
                notify();
            }
            return;
        }
        if (m_playing)
            return;
        const auto start = frameStart(index);
        submitStill(std::make_shared<const IndexedFrame>(std::move(*frame)),
                    start ? std::optional(start->microseconds()) : std::nullopt);
    });
    notify();
}

void VideoSession::showStill(PlaybackPipeline::Output out)
{
    if (m_playing || out.epoch != m_still || !out.frame)
        return;
    m_stillFrame.reset();
    if (out.frame != m_shown) {
        m_shown = std::move(out.frame);
        m_overlayTime.reset();
        m_lastPresent.reset();
    }
    presentRendered(out);
    notify();
}

void VideoSession::presentRendered(PlaybackPipeline::Output &out)
{
    if (out.subtitles == 0 || out.subtitles != m_subtitleSerial) {
        render();
        return present();
    }
    m_overlay = m_hasSubtitles ? std::move(out.overlay) : nullptr;
    if (m_overlay)
        present(std::optional(out.overlayBounds));
    else
        present();
}

void VideoSession::requestFrame(int index, bool withSubtitles,
                                std::function<void(std::shared_ptr<const IndexedFrame>)> done)
{
    if (m_state != State::Ready || index < 0 || index >= frameCount())
        return done(nullptr);
    const std::weak_ptr<bool> alive = m_alive;
    m_source.frame(index, [this, alive, index, withSubtitles, done](std::expected<IndexedFrame, SourceError> frame) {
        if (alive.expired() || !frame)
            return done(nullptr);
        if (withSubtitles && m_hasSubtitles)
            if (const auto start = frameStart(index))
                if (auto overlay = m_renderer.render(*start, frame->width, frame->height))
                    compositeOverlay(*overlay, reinterpret_cast<std::uint8_t *>(frame->bgra.data()), frame->width,
                                     frame->height, frame->stride);
        done(std::make_shared<const IndexedFrame>(std::move(*frame)));
    });
}

void VideoSession::requestShrunkFrames(int from, int to, int stride, int maxEdge, bool luma,
                                       std::function<void(std::optional<IndexedSourcePort::ShrunkFrames>)> done)
{
    if (m_state != State::Ready || from < 0 || to < from || to >= frameCount() || stride < 1)
        return done(std::nullopt);
    const std::weak_ptr<bool> alive = m_alive;
    m_source.shrunkFrames(from, to, stride, maxEdge, luma, [alive, done](std::expected<IndexedSourcePort::ShrunkFrames, SourceError> frames) {
        if (alive.expired() || !frames)
            return done(std::nullopt);
        done(std::move(*frames));
    });
}

void VideoSession::render()
{
    m_overlay.reset();
    if (!m_hasSubtitles || !m_shown)
        return;
    const auto start = m_overlayTime ? m_overlayTime : frameStart(m_shown->index);
    if (!start)
        return;
    if (auto overlay = renderOverlay(m_renderer, *start, overlaySizeFor(m_shown->width, m_shown->height, m_screen)))
        m_overlay = std::make_shared<const OverlayFrame>(std::move(*overlay));
}

std::shared_ptr<const OverlayFrame> VideoSession::wholeOverlay()
{
    if (!m_overlay || !m_overlay->wholeWidth || !m_shown)
        return m_overlay;
    const auto start = m_overlayTime ? m_overlayTime : frameStart(m_shown->index);
    if (!start)
        return nullptr;
    OverlaySize size = overlaySizeFor(m_shown->width, m_shown->height, m_screen);
    size.window = {};
    auto overlay = renderOverlay(m_renderer, *start, size);
    return overlay ? std::make_shared<const OverlayFrame>(std::move(*overlay)) : nullptr;
}

visual::SourceGeometry VideoSession::sourceGeometry() const
{
    if (m_state != State::Ready)
        return {};
    if (m_geometry.valid())
        return m_geometry;
    if (m_shown)
        return {m_shown->width, m_shown->height, 0, 1};
    return {};
}

void VideoSession::present(std::optional<std::optional<PixelRect>> overlayBounds)
{
    if (!m_presenter || !m_shown)
        return;
    Presentation p;
    p.generation = m_shown->generation;
    p.frame = m_shown;
    p.overlay = m_overlay;
    if (overlayBounds) {
        p.overlayBoundsKnown = true;
        p.overlayBounds = *overlayBounds;
    }
    const auto geometry = sourceGeometry();
    if (geometry.sarNum > 0 && geometry.sarDen > 0)
        p.transform.pixelAspect = static_cast<double>(geometry.sarNum) / static_cast<double>(geometry.sarDen);
    const std::weak_ptr<bool> alive = m_alive;
    const auto shown = m_shown;
    m_presenter->present(std::move(p), [this, alive, shown](PresentResult result) {
        if (alive.expired() || shown != m_shown)
            return;
        m_lastPresent = result;
        if (m_playing && shown->index < 0)
            return;
        notify();
    });
}

void VideoSession::cancelOpen()
{
    if (m_state != State::Opening)
        return;
    close(); // also cancels the source's open
}

bool VideoSession::dummy() const
{
    return isDummyVideo(m_path);
}

bool VideoSession::play()
{
    if (m_beforePlay && m_state == State::Ready && !m_playing)
        m_beforePlay();
    // A dummy video has no file for the general player.
    if (!m_player || m_state != State::Ready || m_playing || dummy())
        return false;
    m_playEndMs = 0;
    // A pause's indexed frame may still be on its way.
    const auto from = reportedFrame();
    return startPlayback(from ? streamUs(*from) : 0);
}

bool VideoSession::playLine(int startMs, int endMs, bool loop)
{
    if (m_beforePlay && m_state == State::Ready)
        m_beforePlay();
    if (!m_player || m_state != State::Ready || m_starts.empty())
        return false;
    const LegacyTimebase timebase = legacyTimebase();
    int end = timebase.msAt(timebase.frameAt(endMs) - 1);
    const int duration = static_cast<int>(m_starts.back().microseconds() / 1000);
    if (startMs >= end || startMs >= duration)
        return false;
    if (duration < end)
        end = duration;
    if (m_playing)
        pause();
    const int frame = timebase.clampFrame(timebase.frameAt(startMs));
    showFrame(frame);
    m_playEndMs = end;
    m_loop = loop;
    m_loopStartMs = startMs;
    m_loopEndMs = endMs;
    return startPlayback(streamUs(frame));
}

void VideoSession::setGeneralPlayer(GeneralPlayerPort *player)
{
    if (player == m_player)
        return;
    if (m_playing)
        pause();
    m_player = player;
    m_playerPath.clear();
    m_preparing = false;
    m_failedPath.clear();
    ++m_playEpoch; // drops the previous player's pending answers
}

void VideoSession::preparePlayer()
{
    if (!m_player || m_state != State::Ready || dummy() || m_playing || m_preparing || m_playerPath == m_path
        || playerFailed())
        return;
    m_preparing = true;
    const std::uint64_t epoch = m_playEpoch;
    const std::weak_ptr<bool> alive = m_alive;
    const std::string path = m_path;
    m_player->open(path, [this, alive, epoch, path](std::expected<MediaDescription, PlayerError> opened) {
        if (alive.expired() || epoch != m_playEpoch)
            return;
        m_preparing = false;
        if (path != m_path)
            return;
        if (!opened) {
            m_failedPath = path;
            return notify();
        }
        m_playerPath = path;
        if (m_audioOrdinal >= 0 && m_audioOrdinal < static_cast<int>(opened->audioTracks.size()))
            m_player->selectAudioTrack(m_audioOrdinal);
        notify();
    });
}

std::string VideoSession::playerVideoCodec() const
{
    if (!m_player)
        return {};
    const MediaDescription d = m_player->description();
    if (d.activeVideo < 0 || d.activeVideo >= static_cast<int>(d.videoTracks.size()))
        return {};
    return d.videoTracks[static_cast<std::size_t>(d.activeVideo)].codec;
}

bool VideoSession::startPlayback(std::int64_t fromUs)
{
    if (playerFailed()) {
        ++m_playbackFailures;
        notify();
        return false;
    }
    m_preparing = false;
    m_playing = true;
    m_stopped = false;
    const std::uint64_t epoch = ++m_playEpoch;
    const std::weak_ptr<bool> alive = m_alive;
    auto start = [this, alive, epoch, fromUs] {
        m_player->seek(fromUs, [this, alive, epoch](std::expected<SeekResult, PlayerError> sought) {
            if (alive.expired() || epoch != m_playEpoch || !m_playing)
                return;
            if (!sought) {
                m_playing = false;
                if (sought.error() == PlayerError::NoVideoFrame)
                    ++m_playbackFailures;
                return notify();
            }
            m_player->play();
        });
    };
    if (m_playerPath == m_path) {
        if (m_audioOrdinal >= 0) // the same file reopened may have another track chosen
            m_player->selectAudioTrack(m_audioOrdinal);
        start();
    } else {
        m_player->open(m_path, [this, alive, epoch, start](std::expected<MediaDescription, PlayerError> opened) {
            if (alive.expired() || epoch != m_playEpoch || !m_playing)
                return;
            if (!opened) {
                m_playing = false;
                if (opened.error() != PlayerError::Stale && !dummy()) {
                    m_failedPath = m_path;
                    ++m_playbackFailures;
                }
                return notify();
            }
            m_playerPath = m_path;
            if (m_audioOrdinal >= 0 && m_audioOrdinal < static_cast<int>(opened->audioTracks.size()))
                m_player->selectAudioTrack(m_audioOrdinal);
            start();
        });
    }
    notify();
    return true;
}

void VideoSession::generalFrame(IndexedFrame frame, std::int64_t startUs)
{
    if (!m_playing)
        return;
    frame.generation = m_source.generation();
    PlaybackPipeline::Output out;
    out.epoch = m_playEpoch;
    out.startUs = startUs;
    out.frame = std::make_shared<const IndexedFrame>(std::move(frame));
    showGeneral(std::move(out));
}

void VideoSession::submitGeneralFrame(std::int64_t startUs, std::optional<std::int64_t> endUs,
                                      PlaybackPipeline::Make make)
{
    if (!m_playing || !make)
        return;
    const std::uint64_t generation = m_source.generation();
    PlaybackPipeline::Input input;
    input.epoch = m_playEpoch;
    input.startUs = startUs;
    input.endUs = endUs;
    input.make = [make = std::move(make), generation](FramePool &pool) {
        auto frame = make(pool);
        if (frame) {
            frame->generation = generation;
            // MUST KILL: index -1 marks a player frame
            frame->index = -1;
        }
        return frame;
    };
    m_pipeline->submit(std::move(input));
}

void VideoSession::showGeneral(PlaybackPipeline::Output out)
{
    if (!m_playing || out.epoch != m_playEpoch || !out.frame)
        return;
    if (m_lastGeneralUs && m_lastGeneralEpoch == out.epoch && out.startUs < *m_lastGeneralUs)
        return;
    const std::int64_t startUs = out.startUs;
    m_lastGeneralUs = startUs;
    m_lastGeneralEpoch = out.epoch;
    m_shown = std::move(out.frame);
    m_overlayTime = core::DocumentTime(subtitleUsAt(startUs));
    m_lastPresent.reset();
    presentRendered(out);
    notify();
    if (m_playEndMs > 0)
        if (const auto at = frameHolding(startUs))
            if (m_starts[static_cast<std::size_t>(*at)].microseconds() / 1000 >= m_playEndMs) {
                const bool again = m_loop;
                pause();
                if (again)
                    playLine(m_loopStartMs, m_loopEndMs, true);
            }
}

bool VideoSession::pause()
{
    if (!m_playing)
        return false;
    m_playEndMs = 0;
    m_player->pause();
    m_playing = false;
    ++m_playEpoch;
    int index = m_requested.value_or(0);
    if (m_lastGeneralUs)
        if (const auto frame = frameHolding(*m_lastGeneralUs))
            index = *frame;
    showFrame(index);
    return true;
}

bool VideoSession::stop()
{
    if (m_state != State::Ready)
        return false;
    if (m_playing) {
        m_player->pause();
        m_playing = false;
        m_playEndMs = 0;
        m_stopped = true;
        ++m_playEpoch;
    }
    showFrame(0);
    return true;
}

namespace {

std::int64_t msOf(core::DocumentTime t)
{
    return t.microseconds() / 1000;
}

}

std::optional<int> VideoSession::lastFrameBefore(core::DocumentTime end) const
{
    if (!m_timeline)
        return std::nullopt;
    const core::DocumentTime before(std::max<std::int64_t>(0, end.microseconds() - 1000));
    const auto frame = m_timeline->frameContaining(before);
    return frame ? static_cast<int>(frame->value()) : (before.microseconds() <= 0 ? 0 : frameCount() - 1);
}

void VideoSession::seekToEnd(core::DocumentTime end)
{
    if (const auto frame = lastFrameBefore(end))
        showFrame(*frame);
}

std::optional<int> VideoSession::jumpOrigin() const
{
    const auto from = m_playing ? currentFrame() : m_requested;
    if (!from || *from < 0 || *from >= frameCount())
        return std::nullopt;
    return from;
}

void VideoSession::jumpTo(int frame)
{
    if (m_playing)
        seekFrame(frame);
    else
        showFrame(frame);
}

bool VideoSession::seekBy(std::int64_t ms)
{
    const auto from = m_state == State::Ready ? jumpOrigin() : std::nullopt;
    if (!from || !m_timeline)
        return false;
    const std::int64_t target = msOf(m_starts[static_cast<std::size_t>(*from)]) + ms;
    if (target <= 0) {
        jumpTo(0);
        return true;
    }
    const auto frame = m_timeline->frameAtOrAfter(core::DocumentTime(target * 1000));
    jumpTo(frame ? static_cast<int>(frame->value()) : frameCount() - 1);
    return true;
}

LegacyTimebase VideoSession::legacyTimebase() const
{
    if (m_state != State::Ready) {
        if (!m_frameTimes)
            return {};
        std::vector<int> held;
        for (std::int64_t frame = 0; frame < m_frameTimes->heldFrames(); ++frame)
            held.push_back(static_cast<int>(m_frameTimes->startOf(frame)));
        return LegacyTimebase(std::move(held), m_frameTimes->fps());
    }
    std::vector<int> timecodes;
    timecodes.reserve(m_starts.size());
    for (const auto start : m_starts)
        timecodes.push_back(static_cast<int>(start.microseconds() / 1000));
    return LegacyTimebase(std::move(timecodes), m_fps);
}

void VideoSession::setFrameTimes(std::optional<AegisubFrameTimes> times)
{
    m_frameTimes = std::move(times);
    ++m_frameTimesSerial;
    if (m_state != State::Ready)
        return notify();
    applyFrameTimes();
    if (!m_playing) {
        render();
        present();
    }
    notify();
}

std::optional<AegisubFrameTimes> VideoSession::aegisubFrameTimes() const
{
    if (m_frameTimes)
        return m_frameTimes;
    if (m_state != State::Ready)
        return std::nullopt;
    std::vector<std::int64_t> starts;
    starts.reserve(m_streamStarts.size());
    for (const auto start : m_streamStarts)
        starts.push_back(msOf(start));
    return AegisubFrameTimes::fromFrameStarts(std::move(starts));
}

void VideoSession::applyFrameTimes()
{
    if (m_frameTimes && !m_streamStarts.empty()) {
        m_starts.clear();
        m_starts.reserve(m_streamStarts.size());
        for (std::size_t frame = 0; frame < m_streamStarts.size(); ++frame)
            m_starts.emplace_back(m_frameTimes->startOf(static_cast<std::int64_t>(frame)) * 1000);
        m_fps = m_frameTimes->fps();
    } else {
        m_starts = m_streamStarts;
        m_fps = m_streamFps;
    }
    m_timeline.reset();
    if (!m_starts.empty())
        m_timeline = core::FrameTimeline::indexed(m_starts);
    if (m_pipeline)
        m_pipeline->setTimeMap(timeMap());
}

PlaybackPipeline::TimeMap VideoSession::timeMap() const
{
    if (!m_frameTimes || m_streamStarts.empty())
        return {};
    auto stream = std::make_shared<const std::vector<core::DocumentTime>>(m_streamStarts);
    auto subtitle = std::make_shared<const std::vector<core::DocumentTime>>(m_starts);
    return [stream, subtitle](std::int64_t us) {
        const auto after = std::upper_bound(stream->begin(), stream->end(), core::DocumentTime(us));
        const auto frame = after == stream->begin() ? 0 : static_cast<std::size_t>(after - stream->begin() - 1);
        return (*subtitle)[frame].microseconds() + std::max<std::int64_t>(0, us - (*stream)[frame].microseconds());
    };
}

std::int64_t VideoSession::streamUs(int frame) const
{
    if (m_streamStarts.empty())
        return 0;
    const auto at = std::clamp<std::size_t>(static_cast<std::size_t>(std::max(frame, 0)), 0, m_streamStarts.size() - 1);
    return m_streamStarts[at].microseconds();
}

std::int64_t VideoSession::subtitleUsAt(std::int64_t streamUs) const
{
    if (!m_frameTimes || m_streamStarts.empty())
        return streamUs;
    const auto frame = static_cast<std::size_t>(frameHolding(streamUs).value_or(0));
    return m_starts[frame].microseconds() + std::max<std::int64_t>(0, streamUs - m_streamStarts[frame].microseconds());
}

int VideoSession::tellMs() const
{
    if (m_state != State::Ready || m_starts.empty())
        return 0;
    if (m_playing && m_lastGeneralUs)
        return static_cast<int>(subtitleUsAt(*m_lastGeneralUs) / 1000);
    const int frame = std::clamp(m_requested.value_or(0), 0, frameCount() - 1);
    return static_cast<int>(msOf(m_starts[static_cast<std::size_t>(frame)]));
}

int VideoSession::durationMs() const
{
    return m_state == State::Ready && !m_starts.empty() ? static_cast<int>(msOf(m_starts.back())) : 0;
}

void VideoSession::seekKeepPlaying(core::DocumentTime time, bool startTime)
{
    if (!m_playing || !m_timeline) {
        if (startTime)
            seekTo(time);
        else
            seekToEnd(time);
        return;
    }
    int frame = 0;
    if (startTime) {
        const auto at = m_timeline->frameAtOrAfter(time);
        frame = at ? static_cast<int>(at->value()) : frameCount() - 1;
    } else {
        const core::DocumentTime before(std::max<std::int64_t>(0, time.microseconds() - 1000));
        const auto at = m_timeline->frameContaining(before);
        frame = at ? static_cast<int>(at->value()) : (before.microseconds() <= 0 ? 0 : frameCount() - 1);
    }
    m_requested = frame;
    m_playEndMs = 0;
    startPlayback(streamUs(frame));
}

std::optional<int> VideoSession::frameHolding(std::int64_t us) const
{
    if (!m_streamTimeline || m_streamStarts.empty())
        return std::nullopt;
    const core::DocumentTime time(us);
    if (const auto at = m_streamTimeline->frameContaining(time))
        return static_cast<int>(at->value());
    // The last frame's interval has no known end.
    if (time >= m_streamStarts.back())
        return frameCount() - 1;
    if (time < m_streamStarts.front())
        return 0;
    return std::nullopt;
}

std::optional<int> VideoSession::currentFrame() const
{
    if (m_playing && m_lastGeneralUs && m_lastGeneralEpoch == m_playEpoch)
        if (const auto at = frameHolding(*m_lastGeneralUs))
            return at;
    return m_requested;
}

std::optional<int> VideoSession::reportedFrame() const
{
    if (!m_playing && m_shown && m_shown->index >= 0)
        return m_shown->index;
    return currentFrame();
}

bool VideoSession::seekFrame(int index)
{
    if (m_state != State::Ready || index < 0 || index >= frameCount())
        return false;
    if (!m_playing) {
        showFrame(index);
        return true;
    }
    m_requested = index;
    m_lastGeneralUs.reset();
    m_playEndMs = 0;
    return startPlayback(streamUs(index));
}

bool VideoSession::isKeyframe(int index) const
{
    return std::binary_search(m_keyframes.begin(), m_keyframes.end(), index);
}

bool VideoSession::nextKeyframe()
{
    const auto from = m_state == State::Ready ? jumpOrigin() : std::nullopt;
    if (!from || m_keyframes.empty())
        return false;
    const std::int64_t now = msOf(m_starts[static_cast<std::size_t>(*from)]);
    int target = m_keyframes.front();
    for (const int k : m_keyframes)
        if (msOf(m_starts[static_cast<std::size_t>(k)]) > now) {
            target = k;
            break;
        }
    jumpTo(target);
    return true;
}

bool VideoSession::previousKeyframe()
{
    const auto from = m_state == State::Ready ? jumpOrigin() : std::nullopt;
    if (!from || m_keyframes.empty())
        return false;
    const std::int64_t now = msOf(m_starts[static_cast<std::size_t>(*from)]);
    int target = m_keyframes.back();
    for (auto it = m_keyframes.rbegin(); it != m_keyframes.rend(); ++it)
        if (msOf(m_starts[static_cast<std::size_t>(*it)]) < now) {
            target = *it;
            break;
        }
    jumpTo(target);
    return true;
}

int VideoSession::tell() const
{
    if (m_state != State::Ready)
        return 0;
    if (m_playing && m_lastGeneralUs)
        return static_cast<int>(*m_lastGeneralUs / 1000);
    const auto frame = m_shown && m_shown->index >= 0 ? std::optional(m_shown->index) : m_requested;
    if (!frame || *frame < 0 || *frame >= frameCount())
        return 0;
    return static_cast<int>(msOf(m_starts[static_cast<std::size_t>(*frame)]));
}

bool VideoSession::seekToMs(int ms)
{
    if (m_state != State::Ready || !m_timeline)
        return false;
    int frame = 0;
    if (ms > 0) {
        const auto at = m_timeline->frameAtOrAfter(core::DocumentTime(std::int64_t{ms} * 1000));
        frame = at ? static_cast<int>(at->value()) : frameCount() - 1;
    }
    if (m_playing) {
        if (looping())
            m_playEndMs = 0; // a seek ends the loop; playing goes on
        m_requested = frame;
        m_lastGeneralUs.reset();
        return startPlayback(frameStart(frame).value_or(core::DocumentTime(0)).microseconds());
    }
    showFrame(frame);
    return true;
}

bool VideoSession::restartToggled()
{
    if (m_state != State::Ready)
        return false;
    if (m_playing) {
        seekToMs(0);
        return pause();
    }
    showFrame(0);
    if (!m_player || dummy())
        return true;
    m_playEndMs = 0;
    return startPlayback(frameStart(0).value_or(core::DocumentTime(0)).microseconds());
}

bool VideoSession::selectPlaybackAudioTrack(int ordinal)
{
    if (m_state != State::Ready || ordinal < 0 || ordinal >= static_cast<int>(m_audioTracks.size()))
        return false;
    m_audioOrdinal = ordinal;
    if (m_player && m_playerPath == m_path)
        m_player->selectAudioTrack(ordinal);
    notify();
    return true;
}

void VideoSession::setKeyframes(std::vector<int> frames)
{
    std::sort(frames.begin(), frames.end());
    frames.erase(std::unique(frames.begin(), frames.end()), frames.end());
    m_keyframes = std::move(frames);
}

}
