#include "hikari/backends/helper_host.h"

#include <QTimer>

namespace hikari::backends::helper {

HelperHost::HelperHost(QString program, QStringList arguments, std::uint32_t protocolVersion, QObject *parent)
    : HelperHost(std::move(program), std::move(arguments), protocolVersion, Limits{}, parent)
{
}

HelperHost::HelperHost(QString program, QStringList arguments, std::uint32_t protocolVersion, Limits limits,
                       QObject *parent)
    : QObject(parent), m_program(std::move(program)), m_arguments(std::move(arguments)), m_version(protocolVersion),
      m_limits(limits)
{
    m_process.setProcessChannelMode(QProcess::SeparateChannels);
    m_process.setReadChannel(QProcess::StandardOutput);
    connect(&m_process, &QProcess::readyReadStandardOutput, this, &HelperHost::readOutput);
    connect(&m_process, &QProcess::readyReadStandardError, this, &HelperHost::readDiagnostics);
    // QProcess signals these from inside its own notifiers; queued, lost's handlers may delete this host.
    connect(&m_process, &QProcess::finished, this, [this] { fail(); }, Qt::QueuedConnection);
    connect(&m_process, &QProcess::errorOccurred, this, [this](QProcess::ProcessError e) {
        if (e == QProcess::FailedToStart || e == QProcess::Crashed)
            fail();
    }, Qt::QueuedConnection);
}

HelperHost::~HelperHost()
{
    disconnect(&m_process, nullptr, this, nullptr);
    if (m_process.state() != QProcess::NotRunning) {
        flush();
        m_process.closeWriteChannel();
        if (!m_process.waitForFinished(2000)) {
            m_process.kill();
            m_process.waitForFinished(2000);
        }
    }
}

void HelperHost::start()
{
    if (m_state != State::Idle)
        return;
    m_state = State::Starting;
    if (m_prepare)
        m_prepare(m_process);
    m_process.start(m_program, m_arguments);
    QTimer::singleShot(m_limits.handshakeMs, this, [this] {
        if (m_state == State::Starting)
            readPending();
        if (m_state == State::Starting)
            stop();
    });
}

void HelperHost::readPending()
{
    // Qt watches stdout only after the start notification, and a timer can run before a ready pipe's notifier.
    if (m_process.state() != QProcess::NotRunning)
        m_process.waitForReadyRead(0);
}

void HelperHost::write(const Frame &frame)
{
    const auto header = encodeHeader(frame);
    if (!header)
        return;
    m_outgoing.append(reinterpret_cast<const char *>(header->data()), static_cast<qsizetype>(header->size()));
    m_outgoing.append(reinterpret_cast<const char *>(frame.payload.data()),
                      static_cast<qsizetype>(frame.payload.size()));
    if (!m_flushQueued) {
        m_flushQueued = true;
        QMetaObject::invokeMethod(this, &HelperHost::flush, Qt::QueuedConnection);
    }
}

void HelperHost::flush()
{
    m_flushQueued = false;
    if (m_outgoing.isEmpty())
        return;
    if (m_process.state() != QProcess::NotRunning)
        m_process.write(m_outgoing);
    m_outgoing.clear();
}

void HelperHost::readOutput()
{
    const QByteArray data = m_process.readAllStandardOutput();
    if (m_stopping)
        return;
    m_decoder.feed(reinterpret_cast<const std::byte *>(data.constData()), static_cast<std::size_t>(data.size()));
    while (auto frame = m_decoder.next()) {
        if (m_state == State::Starting) {
            if (frame->kind != Kind::Hello) {
                ++m_rejected;
                continue;
            }
            m_name = QString::fromStdString(textOf(frame->payload));
            if (frame->code != m_version) {
                write(Frame{Kind::Refuse, static_cast<std::uint16_t>(m_version), 0, 0, 0, {}});
                m_state = State::Refused;
                flush();
                m_process.closeWriteChannel();
                emit refused(frame->code);
                return;
            }
            m_session = s_nextSession++;
            write(Frame{Kind::Welcome, 0, m_session, 0, 0, {}});
            m_state = State::Ready;
            emit ready();
            continue;
        }
        if (m_state != State::Ready)
            return;
        const auto it = m_pending.find(frame->request);
        const bool known = frame->session == m_session && it != m_pending.end() &&
                           (frame->kind == Kind::Reply || frame->kind == Kind::Progress ||
                            frame->kind == Kind::Service || frame->kind == Kind::Terminal);
        if (!known || (frame->kind == Kind::Service && frame->payload.size() < 8)) {
            ++m_rejected;
            continue;
        }
        if (frame->kind == Kind::Service) {
            Reader r(frame->payload);
            const auto call = static_cast<std::uint64_t>(r.i64());
            if (!it->second.calls.insert(call).second) {
                ++m_rejected;
                continue;
            }
            frame->payload.erase(frame->payload.begin(), frame->payload.begin() + 8);
            it->second.handler(Event{Kind::Service, Outcome::Ok, std::move(frame->payload), call});
            continue;
        }
        if (frame->kind == Kind::Terminal) {
            Pending pending = std::move(it->second);
            m_pendingBytes -= pending.bytes;
            m_pending.erase(it);
            pending.handler(Event{Kind::Terminal, static_cast<Outcome>(frame->code), std::move(frame->payload)});
        } else {
            it->second.handler(Event{frame->kind, Outcome::Ok, std::move(frame->payload)});
        }
    }
    if (m_decoder.failed())
        stop();
}

std::expected<std::uint64_t, HostError> HelperHost::request(std::uint64_t run, std::vector<std::byte> payload,
                                                            Handler handler)
{
    return send(Kind::Request, run, std::move(payload), std::move(handler));
}

std::expected<std::uint64_t, HostError> HelperHost::push(std::uint64_t run, std::vector<std::byte> payload,
                                                         Handler handler)
{
    return send(Kind::Event, run, std::move(payload), std::move(handler));
}

std::expected<std::uint64_t, HostError> HelperHost::send(Kind kind, std::uint64_t run, std::vector<std::byte> payload,
                                                         Handler handler)
{
    if (m_state != State::Ready)
        return std::unexpected(HostError::NotReady);
    if (m_pending.size() >= m_limits.maxOutstanding || payload.size() > kMaxPayload ||
        m_pendingBytes + payload.size() > m_limits.maxOutstandingBytes)
        return std::unexpected(HostError::Busy);
    const std::uint64_t id = m_nextRequest++;
    const std::size_t bytes = payload.size();
    m_pending.emplace(id, Pending{std::move(handler), bytes});
    m_pendingBytes += bytes;
    write(Frame{kind, 0, m_session, run, id, std::move(payload)});
    return id;
}

void HelperHost::cancel(std::uint64_t request)
{
    if (m_state == State::Ready && m_pending.contains(request))
        write(Frame{Kind::Cancel, 0, m_session, 0, request, {}});
}

bool HelperHost::answer(std::uint64_t request, std::uint64_t call, Outcome outcome, std::vector<std::byte> payload)
{
    const auto it = m_pending.find(request);
    if (m_state != State::Ready || it == m_pending.end() || it->second.calls.erase(call) == 0)
        return false;
    if (payload.size() + 8 > kMaxPayload) {
        outcome = Outcome::Failed;
        payload = bytesOf("the payload is over the 64 MiB frame limit");
    }
    Writer w;
    w.i64(static_cast<std::int64_t>(call));
    auto body = w.take();
    body.insert(body.end(), payload.begin(), payload.end());
    write(Frame{Kind::ServiceReply, static_cast<std::uint16_t>(outcome), m_session, 0, request, std::move(body)});
    return true;
}

void HelperHost::readDiagnostics()
{
    m_diagnostics += m_process.readAllStandardError();
    const auto limit = static_cast<qsizetype>(m_limits.maxDiagnosticBytes);
    if (m_diagnostics.size() > limit) {
        m_droppedDiagnostics += static_cast<std::size_t>(m_diagnostics.size() - limit);
        m_diagnostics.remove(0, m_diagnostics.size() - limit);
    }
}

void HelperHost::stop()
{
    // waitForFinished reads output while it waits; m_stopping drops those replies.
    m_stopping = true;
    m_outgoing.clear();
    if (m_process.state() != QProcess::NotRunning) {
        m_process.kill();
        m_process.waitForFinished(2000);
    }
    fail();
    m_stopping = false;
}

void HelperHost::fail()
{
    readDiagnostics();
    const bool wasLive = m_state == State::Ready || m_state == State::Starting;
    if (m_state != State::Refused)
        m_state = State::Lost;
    auto pending = std::move(m_pending);
    m_pending.clear();
    m_pendingBytes = 0;
    for (auto &[id, p] : pending)
        p.handler(std::unexpected(HostError::HelperLost));
    if (wasLive)
        emit lost();
}

}
