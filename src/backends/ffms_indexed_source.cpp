#include "hikari/backends/ffms_indexed_source.h"

#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QTemporaryFile>
#include <QThread>

#include <algorithm>
#include <cstring>
#include <thread>

#include "hikari/backends/media_protocol.h"

namespace hikari::backends {

using application::SourceError;
using namespace helper;

int defaultBatchDecodeThreads()
{
    return std::clamp(static_cast<int>(std::thread::hardware_concurrency()) / 2, 1, 2);
}

namespace {

SourceError errorOf(HostError e)
{
    switch (e) {
    case HostError::Busy: return SourceError::Busy;
    case HostError::HelperLost: return SourceError::HelperLost;
    case HostError::NotReady: return SourceError::HelperLost;
    }
    return SourceError::BackendFailure;
}

SourceError errorOf(Outcome o, const std::vector<std::byte> &message)
{
    switch (o) {
    case Outcome::Cancelled: return SourceError::Cancelled;
    case Outcome::Unsupported: return SourceError::Unsupported;
    case Outcome::InvalidInput:
        return textOf(message) == "EOF" ? SourceError::EndOfStream
               : textOf(message) == "not open" ? SourceError::NotOpen
                                               : SourceError::InvalidInput;
    default: return SourceError::BackendFailure;
    }
}

application::AudioFailure failureOf(Outcome o, const std::vector<std::byte> &message)
{
    application::AudioFailure failure;
    Reader in(message);
    const std::uint8_t stage = in.u8();
    std::string text = in.str();
    if (!in.ok() || stage > static_cast<std::uint8_t>(application::AudioStage::Host)) {
        text = textOf(message);
        failure.stage = application::AudioStage::Host;
    } else {
        failure.stage = static_cast<application::AudioStage>(stage);
    }
    switch (o) {
    case Outcome::Cancelled: failure.error = SourceError::Cancelled; break;
    case Outcome::Unsupported: failure.error = SourceError::Unsupported; break;
    case Outcome::InvalidInput:
        failure.error = text == "EOF" ? SourceError::EndOfStream
                        : text == "not open" ? SourceError::NotOpen
                                             : SourceError::InvalidInput;
        break;
    default: failure.error = SourceError::BackendFailure; break;
    }
    failure.message = std::move(text);
    if (failure.stage == application::AudioStage::Read && in.ok() && !in.atEnd()) {
        auto samples = in.bytes();
        if (in.ok())
            failure.samples = std::move(samples);
    }
    return failure;
}

application::AudioFailure hostFailure(SourceError error)
{
    return {error, application::AudioStage::Host, {}};
}

}

FfmsIndexedSource::FfmsIndexedSource(QString helperProgram, QObject *parent)
    : QObject(parent), m_program(std::move(helperProgram))
{
}

FfmsIndexedSource::~FfmsIndexedSource()
{
    dropHandoff();
}

void FfmsIndexedSource::dropHandoff()
{
    if (!m_handoff.isEmpty())
        QFile::remove(m_handoff);
    m_handoff.clear();
}

void FfmsIndexedSource::releaseIndexHandoff(const std::string &handoffIndexFile)
{
    if (!handoffIndexFile.empty() && m_handoff.toStdString() == handoffIndexFile)
        dropHandoff();
}

void FfmsIndexedSource::ensureHelper(std::function<void(bool)> ready)
{
    if (m_host && m_host->state() == HelperHost::State::Ready)
        return ready(true);
    auto *host = m_host.get();
    if (!host || host->state() == HelperHost::State::Lost || host->state() == HelperHost::State::Refused) {
        m_host = std::make_unique<HelperHost>(m_program, QStringList{}, media::kProtocolVersion);
        host = m_host.get();
        auto started = std::make_shared<QElapsedTimer>();
        started->start();
        connect(host, &HelperHost::ready, this, [this, started] { m_startupMs = started->nsecsElapsed() / 1e6; },
                Qt::SingleShotConnection);
        connect(host, &HelperHost::lost, this, [this, host] {
            if (host != m_host.get() || host->session() == 0)
                return;
            m_lost = true;
            emit helperLost(m_generation);
        });
    }
    auto shared = std::make_shared<std::function<void(bool)>>(std::move(ready));
    connect(host, &HelperHost::ready, this, [shared] { (*shared)(true); }, Qt::SingleShotConnection);
    connect(host, &HelperHost::refused, this, [shared] { (*shared)(false); }, Qt::SingleShotConnection);
    connect(host, &HelperHost::lost, this, [shared, host] {
        if (host->session() == 0)
            (*shared)(false);
    }, Qt::SingleShotConnection);
    host->start();
}

std::uint64_t FfmsIndexedSource::open(const std::string &path, Progress progress, Opened done)
{
    return openIndexed(path, application::IndexRequest{}, std::move(progress), std::move(done));
}

std::uint64_t FfmsIndexedSource::openIndexed(const std::string &path, const application::IndexRequest &index,
                                             Progress progress, Opened done)
{
    const std::uint64_t generation = ++m_generation;
    m_open = false;
    m_lost = false;
    m_path = path;
    m_index = index;
    m_audio.reset();
    m_display.reset();
    m_openFailure.reset();
    dropHandoff();
    if (!index.indexFile.empty() && index.audioTrack >= 0) {
        QTemporaryFile handoff(QDir::temp().filePath(QStringLiteral("hikari-index-XXXXXX.ffindex")));
        handoff.setAutoRemove(false);
        if (handoff.open()) {
            m_handoff = handoff.fileName();
            handoff.close();
        }
    }
    const std::string handoffFile = m_handoff.toStdString();
    ensureHelper([this, generation, path, index, handoffFile, progress = std::move(progress), done = std::move(done)](bool ok) mutable {
        if (generation != m_generation)
            return done(std::unexpected(ok ? SourceError::Stale : SourceError::MissingDependency));
        if (!ok) {
            dropHandoff();
            return done(std::unexpected(SourceError::MissingDependency));
        }
        auto request = m_host->request(generation,
            Writer().u8(static_cast<std::uint8_t>(media::Command::Open)).str(path).i32(index.audioTrack)
                .str(index.indexFile).str(handoffFile).i32(m_decodeThreads.seek).i32(m_decodeThreads.batch).take(),
            [this, generation, handoffFile, progress, done](std::expected<Event, HostError> e) {
                const auto unused = [&] {
                    if (handoffFile.empty())
                        return;
                    if (m_handoff.toStdString() == handoffFile)
                        dropHandoff();
                    else
                        QFile::remove(QString::fromStdString(handoffFile));
                };
                if (!e) {
                    unused();
                    return done(std::unexpected(errorOf(e.error())));
                }
                Reader in(e->payload);
                if (e->kind == Kind::Progress) {
                    const auto doneCount = in.i64();
                    const auto total = in.i64();
                    if (progress && generation == m_generation)
                        progress(doneCount, total);
                    return;
                }
                if (e->kind != Kind::Terminal)
                    return;
                m_openRequest.reset();
                if (generation != m_generation) {
                    unused();
                    return done(std::unexpected(SourceError::Stale));
                }
                if (e->outcome != Outcome::Ok) {
                    unused();
                    const auto failure = failureOf(e->outcome, e->payload);
                    application::OpenFailure open;
                    switch (failure.stage) {
                    case application::AudioStage::Indexer: open.stage = application::OpenStage::Indexer; break;
                    case application::AudioStage::Indexing: open.stage = application::OpenStage::Indexing; break;
                    case application::AudioStage::Source: open.stage = application::OpenStage::Source; break;
                    case application::AudioStage::Convert: open.stage = application::OpenStage::Convert; break;
                    default: open.stage = application::OpenStage::Host; break;
                    }
                    open.message = failure.message;
                    m_openFailure = std::move(open);
                    return done(std::unexpected(failure.error));
                }
                application::SourceTimeline t;
                t.generation = generation;
                t.track = in.i32();
                t.fpsNumerator = in.i64();
                t.fpsDenominator = in.i64();
                // FFMS2's track time base gives milliseconds; the port's is in seconds.
                t.timeBaseNumerator = in.i64();
                t.timeBaseDenominator = in.i64() * 1000;
                const int count = in.i32();
                t.pts.reserve(static_cast<std::size_t>(std::max(count, 0)));
                for (int i = 0; i < count; ++i)
                    t.pts.push_back(in.i64());
                t.firstAudioTrack = in.i32();
                const std::int32_t audioCount = in.i32();
                for (std::int32_t i = 0; in.ok() && i < audioCount; ++i)
                    t.audioTracks.push_back(in.i32());
                const std::int32_t keyframeCount = in.i32();
                for (std::int32_t i = 0; in.ok() && i < keyframeCount; ++i)
                    t.keyframes.push_back(in.i32());
                t.newIndex = in.u8() != 0;
                const bool handedOff = in.u8() != 0;
                t.width = in.i32();
                t.height = in.i32();
                t.sarNum = in.i32();
                t.sarDen = in.i32();
                t.colorSpace = in.i32();
                t.colorRange = in.i32();
                t.colorPrimaries = in.i32();
                t.transfer = in.i32();
                t.pixelFormat.name = in.str();
                t.pixelFormat.rgb = in.u8() != 0;
                t.pixelFormat.components = in.i32();
                t.pixelFormat.chromaShiftX = in.i32();
                t.pixelFormat.chromaShiftY = in.i32();
                t.pixelFormat.bitDepth = in.i32();
                if (!in.ok()) {
                    unused();
                    return done(std::unexpected(SourceError::BackendFailure));
                }
                if (handedOff && !handoffFile.empty())
                    t.handoffIndexFile = handoffFile;
                else
                    unused();
                m_open = true;
                done(std::move(t));
            });
        if (!request) {
            dropHandoff();
            return done(std::unexpected(errorOf(request.error())));
        }
        m_openRequest = *request;
    });
    return generation;
}

std::uint64_t FfmsIndexedSource::restart(Progress progress, Opened done)
{
    if (m_path.empty()) {
        done(std::unexpected(SourceError::NotOpen));
        return 0;
    }
    return openIndexed(m_path, m_index, std::move(progress), std::move(done));
}

void FfmsIndexedSource::cancelOpen()
{
    if (m_host && m_openRequest)
        m_host->cancel(*m_openRequest);
}

template <typename R>
std::pair<std::uint64_t, std::function<void(R)>> FfmsIndexedSource::track(std::function<void(R)> done)
{
    const std::uint64_t ticket = ++m_nextRead;
    auto slot = std::make_shared<std::function<void(R)>>(std::move(done));
    m_reads[ticket].cancel = [slot] {
        if (auto d = std::exchange(*slot, nullptr))
            d(std::unexpected(SourceError::Cancelled));
    };
    auto finish = [this, ticket, slot](R result) {
        m_reads.erase(ticket);
        if (auto d = std::exchange(*slot, nullptr))
            d(std::move(result));
    };
    return {ticket, finish};
}

void FfmsIndexedSource::frame(int index, FrameReady done)
{
    if (m_lost)
        return done(std::unexpected(SourceError::HelperLost));
    if (!m_open || !m_host)
        return done(std::unexpected(SourceError::NotOpen));
    const std::uint64_t generation = m_generation;
    auto [ticket, finish] = this->track(std::move(done));
    auto pixels = std::make_shared<std::vector<std::byte>>();
    auto request = m_host->request(generation,
        Writer().u8(static_cast<std::uint8_t>(media::Command::Frame)).i32(index).take(),
        [generation, index, pixels, finish, this](std::expected<Event, HostError> e) {
            if (!e)
                return finish(std::unexpected(errorOf(e.error())));
            if (e->kind == Kind::Reply) {
                if (pixels->empty())
                    *pixels = std::move(e->payload);
                else
                    pixels->insert(pixels->end(), e->payload.begin(), e->payload.end());
                return;
            }
            if (e->kind != Kind::Terminal)
                return;
            if (generation != m_generation)
                return finish(std::unexpected(SourceError::Stale));
            if (e->outcome != Outcome::Ok)
                return finish(std::unexpected(errorOf(e->outcome, e->payload)));
            Reader in(e->payload);
            application::IndexedFrame f;
            f.generation = generation;
            f.index = index;
            f.width = in.i32();
            f.height = in.i32();
            f.stride = in.i32();
            f.pts = in.i64();
            f.bgra = std::move(*pixels);
            if (!in.ok() || !in.atEnd() || f.width <= 0 || f.height <= 0 || f.stride < f.width * 4 ||
                f.bgra.size() != static_cast<std::size_t>(f.stride) * static_cast<std::size_t>(f.height))
                return finish(std::unexpected(SourceError::BackendFailure));
            finish(std::move(f));
        });
    if (!request)
        return finish(std::unexpected(errorOf(request.error())));
    m_reads[ticket].request = *request;
}

void FfmsIndexedSource::shrunkFrames(int from, int to, int stride, int maxEdge, bool luma, ShrunkFramesReady done)
{
    if (m_lost)
        return done(std::unexpected(SourceError::HelperLost));
    if (!m_open || !m_host)
        return done(std::unexpected(SourceError::NotOpen));
    const std::uint64_t generation = m_generation;
    auto [ticket, finish] = this->track(std::move(done));
    const int decoders = std::clamp(QThread::idealThreadCount() / 2, 1, 4);
    auto frames = std::make_shared<application::IndexedSourcePort::ShrunkFrames>();
    auto request = m_host->request(generation,
        Writer()
            .u8(static_cast<std::uint8_t>(media::Command::FrameBatch))
            .i32(from)
            .i32(to)
            .i32(stride)
            .i32(maxEdge)
            .u8(luma ? 1 : 0)
            .i32(decoders)
            .i32(static_cast<std::int32_t>(m_batchIdle.count()))
            .take(),
        [generation, from, stride, frames, finish, this](std::expected<Event, HostError> e) {
            if (!e)
                return finish(std::unexpected(errorOf(e.error())));
            if (generation != m_generation)
                return finish(std::unexpected(SourceError::Stale));
            if (e->kind == Kind::Reply) {
                Reader in(e->payload);
                const int frame = in.i32(), width = in.i32(), height = in.i32();
                const auto pixels = in.view();
                const int expected = from + static_cast<int>(frames->pixels.size()) * stride;
                if (!in.ok() || frame != expected || width <= 0 || height <= 0 ||
                    (!frames->pixels.empty() && (width != frames->width || height != frames->height)))
                    return finish(std::unexpected(SourceError::BackendFailure));
                frames->width = width;
                frames->height = height;
                frames->pixels.emplace_back(reinterpret_cast<const char *>(pixels.data()), pixels.size());
                return;
            }
            if (e->kind != Kind::Terminal)
                return;
            if (e->outcome != Outcome::Ok)
                return finish(std::unexpected(errorOf(e->outcome, e->payload)));
            Reader in(e->payload);
            if (in.i32() != static_cast<int>(frames->pixels.size()) || !in.ok())
                return finish(std::unexpected(SourceError::BackendFailure));
            finish(std::move(*frames));
        });
    if (!request)
        return finish(std::unexpected(errorOf(request.error())));
    m_reads[ticket].request = *request;
}

void FfmsIndexedSource::openBatchDecoders(std::function<void(std::expected<int, SourceError>)> done)
{
    if (!m_open || !m_host)
        return done(std::unexpected(SourceError::NotOpen));
    auto request = m_host->request(m_generation,
        Writer().u8(static_cast<std::uint8_t>(media::Command::FrameBatchDecoders)).take(),
        [done](std::expected<Event, HostError> e) {
            if (!e)
                return done(std::unexpected(errorOf(e.error())));
            if (e->kind != Kind::Terminal)
                return;
            if (e->outcome != Outcome::Ok)
                return done(std::unexpected(errorOf(e->outcome, e->payload)));
            Reader in(e->payload);
            done(in.i32());
        });
    if (!request)
        done(std::unexpected(errorOf(request.error())));
}

void FfmsIndexedSource::setInputMatrix(int colorSpace, int colorRange, MatrixSet done)
{
    if (m_lost)
        return done(std::unexpected(SourceError::HelperLost));
    if (!m_open || !m_host)
        return done(std::unexpected(SourceError::NotOpen));
    const std::uint64_t generation = m_generation;
    auto request = m_host->request(generation,
        Writer().u8(static_cast<std::uint8_t>(media::Command::InputMatrix)).i32(colorSpace).i32(colorRange).take(),
        [generation, done, this](std::expected<Event, HostError> e) {
            if (!e)
                return done(std::unexpected(errorOf(e.error())));
            if (e->kind != Kind::Terminal)
                return;
            if (generation != m_generation)
                return done(std::unexpected(SourceError::Stale));
            if (e->outcome != Outcome::Ok)
                return done(std::unexpected(errorOf(e->outcome, e->payload)));
            done({});
        });
    if (!request)
        done(std::unexpected(errorOf(request.error())));
}

void FfmsIndexedSource::openAudio(int track, AudioOpened done)
{
    if (m_lost)
        return done(std::unexpected(SourceError::HelperLost));
    if (!m_open || !m_host)
        return done(std::unexpected(SourceError::NotOpen));
    const std::uint64_t generation = m_generation;
    auto [ticket, finish] = this->track(std::move(done));
    auto request = m_host->request(generation,
        Writer().u8(static_cast<std::uint8_t>(media::Command::OpenAudio)).i32(track).take(),
        [generation, finish, this](std::expected<Event, HostError> e) {
            if (!e)
                return finish(std::unexpected(errorOf(e.error())));
            if (e->kind != Kind::Terminal)
                return;
            if (generation != m_generation)
                return finish(std::unexpected(SourceError::Stale));
            if (e->outcome != Outcome::Ok)
                return finish(std::unexpected(errorOf(e->outcome, e->payload)));
            Reader in(e->payload);
            application::AudioInfo a;
            a.generation = generation;
            a.track = in.i32();
            const int format = in.i32();
            a.sampleRate = in.i32();
            a.bitsPerSample = in.i32();
            a.channels = in.i32();
            a.channelLayout = in.i64();
            a.sampleCount = in.i64();
            a.originMicroseconds = in.i64();
            if (!in.ok() || format < 0 || format > 4 || a.channels <= 0 || a.bitsPerSample % 8 != 0)
                return finish(std::unexpected(SourceError::BackendFailure));
            a.format = static_cast<application::SampleFormat>(format); // FFMS_FMT_* order
            m_audio = a;
            finish(a);
        });
    if (!request)
        return finish(std::unexpected(errorOf(request.error())));
    m_reads[ticket].request = *request;
}

void FfmsIndexedSource::audio(std::int64_t start, std::int64_t count, AudioReady done)
{
    if (m_lost)
        return done(std::unexpected(SourceError::HelperLost));
    if (!m_audio || !m_host)
        return done(std::unexpected(SourceError::NotOpen));
    const std::uint64_t generation = m_generation;
    auto [ticket, finish] = this->track(std::move(done));
    const application::AudioInfo info = *m_audio;
    auto request = m_host->request(generation,
        Writer().u8(static_cast<std::uint8_t>(media::Command::Audio)).i64(start).i64(count).take(),
        [generation, info, finish, this](std::expected<Event, HostError> e) {
            if (!e)
                return finish(std::unexpected(errorOf(e.error())));
            if (e->kind != Kind::Terminal)
                return;
            if (generation != m_generation)
                return finish(std::unexpected(SourceError::Stale));
            if (e->outcome != Outcome::Ok)
                return finish(std::unexpected(errorOf(e->outcome, e->payload)));
            Reader in(e->payload);
            application::AudioBlock b;
            b.generation = generation;
            b.start = in.i64();
            b.count = in.i64();
            b.format = info.format;
            b.channels = info.channels;
            b.samples = in.bytes();
            const auto expected = static_cast<std::size_t>(b.count) * static_cast<std::size_t>(info.channels) *
                                  static_cast<std::size_t>(info.bitsPerSample / 8);
            if (!in.ok() || b.count < 0 || b.samples.size() != expected)
                return finish(std::unexpected(SourceError::BackendFailure));
            finish(std::move(b));
        });
    if (!request)
        return finish(std::unexpected(errorOf(request.error())));
    m_reads[ticket].request = *request;
}

void FfmsIndexedSource::chapters(const std::string &path, Listed done)
{
    ensureHelper([this, path, done = std::move(done)](bool ok) mutable {
        if (!ok)
            return done(std::unexpected(application::PlayerError::BackendFailure));
        auto request = m_host->request(0,
            Writer().u8(static_cast<std::uint8_t>(media::Command::Chapters)).str(path).take(),
            [done](std::expected<Event, HostError> e) {
                if (!e)
                    return done(std::unexpected(application::PlayerError::BackendFailure));
                if (e->kind != Kind::Terminal)
                    return;
                if (e->outcome != Outcome::Ok)
                    return done(std::unexpected(e->outcome == Outcome::InvalidInput
                                                    ? application::PlayerError::InvalidInput
                                                    : application::PlayerError::ResourceError));
                Reader in(e->payload);
                const std::int32_t n = in.i32();
                std::vector<application::Chapter> list;
                for (std::int32_t i = 0; in.ok() && i < n; ++i) {
                    application::Chapter c;
                    c.startUs = in.i64();
                    c.endUs = in.i64();
                    c.title = in.str();
                    list.push_back(std::move(c));
                }
                if (!in.ok() || n < 0 || !in.atEnd())
                    return done(std::unexpected(application::PlayerError::BackendFailure));
                done(std::move(list));
            });
        if (!request)
            done(std::unexpected(application::PlayerError::BackendFailure));
    });
}

void FfmsIndexedSource::beginPcm(std::int64_t start, std::int64_t count, int outRate, int outChannels, PcmBegun done)
{
    if (m_lost)
        return done(std::unexpected(SourceError::HelperLost));
    if (!m_audio || !m_host)
        return done(std::unexpected(SourceError::NotOpen));
    const std::uint64_t generation = m_generation;
    auto [ticket, finish] = this->track(std::move(done));
    auto request = m_host->request(generation,
        Writer().u8(static_cast<std::uint8_t>(media::Command::PcmBegin)).i64(start).i64(count).i32(outRate)
            .i32(outChannels).take(),
        [generation, outChannels, finish, this](std::expected<Event, HostError> e) {
            if (!e)
                return finish(std::unexpected(errorOf(e.error())));
            if (e->kind != Kind::Terminal)
                return;
            if (generation != m_generation)
                return finish(std::unexpected(SourceError::Stale));
            if (e->outcome != Outcome::Ok)
                return finish(std::unexpected(errorOf(e->outcome, e->payload)));
            Reader in(e->payload);
            application::PcmStream stream;
            stream.generation = generation;
            stream.start = in.i64();
            stream.count = in.i64();
            stream.totalFrames = in.i64();
            if (!in.ok() || stream.count < 0 || stream.totalFrames < 0)
                return finish(std::unexpected(SourceError::BackendFailure));
            m_pcmChannels = outChannels;
            finish(stream);
        });
    if (!request)
        return finish(std::unexpected(errorOf(request.error())));
    m_reads[ticket].request = *request;
}

void FfmsIndexedSource::nextPcm(std::int64_t maxFrames, PcmReady done)
{
    if (m_lost)
        return done(std::unexpected(SourceError::HelperLost));
    if (!m_audio || !m_host || m_pcmChannels <= 0)
        return done(std::unexpected(SourceError::NotOpen));
    const std::uint64_t generation = m_generation;
    const int channels = m_pcmChannels;
    auto [ticket, finish] = this->track(std::move(done));
    auto request = m_host->request(generation,
        Writer().u8(static_cast<std::uint8_t>(media::Command::PcmNext)).i64(maxFrames).take(),
        [generation, channels, finish, this](std::expected<Event, HostError> e) {
            if (!e)
                return finish(std::unexpected(errorOf(e.error())));
            if (e->kind != Kind::Terminal)
                return;
            if (generation != m_generation)
                return finish(std::unexpected(SourceError::Stale));
            if (e->outcome != Outcome::Ok)
                return finish(std::unexpected(errorOf(e->outcome, e->payload)));
            Reader in(e->payload);
            application::PcmChunk chunk;
            chunk.generation = generation;
            chunk.frames = in.i64();
            chunk.end = in.u8() != 0;
            const auto bytes = in.bytes();
            if (!in.ok() || chunk.frames < 0 ||
                bytes.size() != static_cast<std::size_t>(chunk.frames) * channels * sizeof(float))
                return finish(std::unexpected(SourceError::BackendFailure));
            chunk.samples.resize(bytes.size() / sizeof(float));
            std::memcpy(chunk.samples.data(), bytes.data(), bytes.size());
            finish(std::move(chunk));
        });
    if (!request)
        return finish(std::unexpected(errorOf(request.error())));
    m_reads[ticket].request = *request;
}

template <typename R>
std::pair<std::uint64_t, std::function<void(R)>> FfmsIndexedSource::trackDisplay(std::function<void(R)> done)
{
    const std::uint64_t ticket = ++m_nextRead;
    auto slot = std::make_shared<std::function<void(R)>>(std::move(done));
    m_displayReads[ticket].cancel = [slot] {
        if (auto d = std::exchange(*slot, nullptr))
            d(std::unexpected(hostFailure(SourceError::Cancelled)));
    };
    auto finish = [this, ticket, slot](R result) {
        m_displayReads.erase(ticket);
        if (auto d = std::exchange(*slot, nullptr))
            d(std::move(result));
    };
    return {ticket, finish};
}

void FfmsIndexedSource::probe(const std::string &path, Probed done)
{
    ensureHelper([this, path, done = std::move(done)](bool ok) mutable {
        if (!ok)
            return done(std::unexpected(hostFailure(SourceError::MissingDependency)));
        auto request = m_host->request(0,
            Writer().u8(static_cast<std::uint8_t>(media::Command::Probe)).str(path).take(),
            [done](std::expected<Event, HostError> e) {
                if (!e)
                    return done(std::unexpected(hostFailure(errorOf(e.error()))));
                if (e->kind != Kind::Terminal)
                    return;
                if (e->outcome != Outcome::Ok)
                    return done(std::unexpected(failureOf(e->outcome, e->payload)));
                Reader in(e->payload);
                application::MediaProbe probe;
                probe.hasVideo = in.u8() != 0;
                const std::int32_t n = in.i32();
                for (std::int32_t i = 0; in.ok() && i < n; ++i) {
                    application::AudioTrack t;
                    t.index = in.i32();
                    t.hasName = in.u8() != 0;
                    t.name = in.str();
                    t.hasLanguage = in.u8() != 0;
                    t.language = in.str();
                    t.codec = in.str();
                    probe.audio.push_back(std::move(t));
                }
                if (!in.ok() || n < 0 || !in.atEnd())
                    return done(std::unexpected(hostFailure(SourceError::BackendFailure)));
                done(std::move(probe));
            });
        if (!request)
            done(std::unexpected(hostFailure(errorOf(request.error()))));
    });
}

void FfmsIndexedSource::parseDisplayOpen(
    std::uint64_t generation, const Event &e,
    const std::function<void(std::expected<application::DisplayAudioOpened, application::AudioFailure>)> &done)
{
    if (generation != m_generation)
        return done(std::unexpected(hostFailure(SourceError::Stale)));
    if (e.outcome != Outcome::Ok)
        return done(std::unexpected(failureOf(e.outcome, e.payload)));
    Reader in(e.payload);
    application::AudioInfo a;
    a.generation = generation;
    a.track = in.i32();
    const int format = in.i32();
    a.sampleRate = in.i32();
    a.bitsPerSample = in.i32();
    a.channels = in.i32();
    a.channelLayout = in.i64();
    a.sampleCount = in.i64();
    a.originMicroseconds = in.i64();
    const bool newIndex = in.u8() != 0;
    if (!in.ok() || format < 0 || format > 4 || a.channels <= 0 || a.bitsPerSample % 8 != 0)
        return done(std::unexpected(hostFailure(SourceError::BackendFailure)));
    a.format = static_cast<application::SampleFormat>(format); // FFMS_FMT_* order
    m_display = a;
    done(application::DisplayAudioOpened{a, newIndex});
}

void FfmsIndexedSource::openDisplayAudio(const std::string &path, int track, const std::string &indexFile,
                                         Progress progress, application::DisplayAudioPort::Opened done)
{
    const std::uint64_t generation = ++m_generation;
    m_open = false;
    m_lost = false;
    m_path = path;
    m_audio.reset();
    m_display.reset();
    dropHandoff();
    ensureHelper([this, generation, path, track, indexFile, progress = std::move(progress),
                  done = std::move(done)](bool ok) mutable {
        if (!ok)
            return done(std::unexpected(hostFailure(SourceError::MissingDependency)));
        if (generation != m_generation)
            return done(std::unexpected(hostFailure(SourceError::Stale)));
        auto [ticket, finish] = trackDisplay(std::move(done));
        auto request = m_host->request(generation,
            Writer().u8(static_cast<std::uint8_t>(media::Command::OpenDisplayAudio)).str(path).i32(track)
                .str(indexFile).take(),
            [this, generation, progress, finish](std::expected<Event, HostError> e) {
                if (!e)
                    return finish(std::unexpected(hostFailure(errorOf(e.error()))));
                if (e->kind == Kind::Progress) {
                    Reader in(e->payload);
                    const auto doneCount = in.i64();
                    const auto total = in.i64();
                    if (progress && generation == m_generation)
                        progress(doneCount, total);
                    return;
                }
                if (e->kind != Kind::Terminal)
                    return;
                parseDisplayOpen(generation, *e, finish);
            });
        if (!request)
            return finish(std::unexpected(hostFailure(errorOf(request.error()))));
        m_displayReads[ticket].request = *request;
    });
}

void FfmsIndexedSource::displayAudio(const application::BlockRead &read, Read done)
{
    if (m_lost)
        return done(std::unexpected(hostFailure(SourceError::HelperLost)));
    if (!m_display || !m_host)
        return done(std::unexpected(hostFailure(SourceError::NotOpen)));
    const std::uint64_t generation = m_generation;
    auto [ticket, finish] = trackDisplay(std::move(done));
    const application::AudioInfo info = *m_display;
    const auto expected = static_cast<std::size_t>(std::max<std::int64_t>(read.frames, 0)) *
                          static_cast<std::size_t>(info.channels) * static_cast<std::size_t>(info.bitsPerSample / 8);
    auto request = m_host->request(generation,
        Writer()
            .u8(static_cast<std::uint8_t>(media::Command::DisplayRead))
            .i64(read.start)
            .i64(read.frames)
            .i64(read.decode)
            .u8(read.fresh ? 1 : 0)
            .take(),
        [generation, info, expected, finish, this](std::expected<Event, HostError> e) {
            if (!e)
                return finish(std::unexpected(hostFailure(errorOf(e.error()))));
            if (e->kind != Kind::Terminal)
                return;
            if (generation != m_generation)
                return finish(std::unexpected(hostFailure(SourceError::Stale)));
            if (e->outcome != Outcome::Ok) {
                auto failure = failureOf(e->outcome, e->payload);
                if (!failure.samples.empty() && failure.samples.size() != expected)
                    failure.samples.clear();
                return finish(std::unexpected(std::move(failure)));
            }
            Reader in(e->payload);
            application::AudioBlock b;
            b.generation = generation;
            b.start = in.i64();
            b.count = in.i64();
            b.format = info.format;
            b.channels = info.channels;
            b.samples = in.bytes();
            if (!in.ok() || b.count < 0 || b.samples.size() != expected)
                return finish(std::unexpected(hostFailure(SourceError::BackendFailure)));
            finish(std::move(b));
        });
    if (!request)
        return finish(std::unexpected(hostFailure(errorOf(request.error()))));
    m_displayReads[ticket].request = *request;
}

void FfmsIndexedSource::cancelDisplay()
{
    auto reads = std::move(m_displayReads);
    m_displayReads.clear();
    for (auto &[ticket, read] : reads) {
        if (m_host && read.request)
            m_host->cancel(read.request);
        read.cancel();
    }
}

void FfmsIndexedSource::close()
{
    closeAll();
}

void FfmsIndexedSource::closeDisplay()
{
    closeAll();
}

void FfmsIndexedSource::closeAll()
{
    cancelOpen();
    cancelReads();
    cancelDisplay();
    ++m_generation;
    m_open = false;
    m_path.clear();
    m_audio.reset();
    m_display.reset();
    m_pcmChannels = 0;
    if (m_host && m_host->state() == HelperHost::State::Ready)
        (void)m_host->request(m_generation, Writer().u8(static_cast<std::uint8_t>(media::Command::Close)).take(),
                              [](std::expected<Event, HostError>) {});
}

void FfmsIndexedSource::cancelReads()
{
    auto reads = std::move(m_reads);
    m_reads.clear();
    for (auto &[ticket, read] : reads) {
        if (m_host && read.request)
            m_host->cancel(read.request);
        read.cancel();
    }
}

}
