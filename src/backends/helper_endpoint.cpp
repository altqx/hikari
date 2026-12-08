#include "hikari/backends/helper_endpoint.h"

#include <condition_variable>
#include <cstdio>
#include <deque>
#include <map>
#include <mutex>
#include <thread>

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#else
#include <unistd.h>
#endif

namespace hikari::backends::helper {

namespace {

std::mutex g_out;
int g_protocolFd = 1;

void writeAll(const std::byte *data, std::size_t size)
{
    std::size_t done = 0;
    while (done < size) {
#ifdef _WIN32
        const int n = ::_write(g_protocolFd, data + done, static_cast<unsigned>(size - done));
#else
        const auto n = ::write(g_protocolFd, data + done, size - done);
#endif
        if (n <= 0)
            return;
        done += static_cast<std::size_t>(n);
    }
}

bool write(const Frame &frame)
{
    const auto header = encodeHeader(frame);
    if (!header)
        return false;
    std::lock_guard lock(g_out);
    writeAll(header->data(), header->size());
    writeAll(frame.payload.data(), frame.payload.size());
    return true;
}

void protectProtocolChannel()
{
    std::fflush(stdout);
#ifdef _WIN32
    _setmode(_fileno(stdin), _O_BINARY);
    g_protocolFd = ::_dup(1);
    _setmode(g_protocolFd, _O_BINARY);
    ::_dup2(2, 1);
    SetStdHandle(STD_OUTPUT_HANDLE, GetStdHandle(STD_ERROR_HANDLE));
#else
    g_protocolFd = ::dup(1);
    ::dup2(2, 1);
#endif
}

struct Inbox {
    std::mutex mutex;
    std::condition_variable ready;
    std::deque<Frame> frames;
    std::map<std::uint64_t, Frame> serviceReplies;
    bool closed = false;
    std::uint64_t cancelRequest = 0;
};

std::uint64_t callIdOf(const Frame &frame)
{
    Reader r(frame.payload);
    const auto id = static_cast<std::uint64_t>(r.i64());
    return r.ok() ? id : 0;
}

class StdResponder : public Responder {
public:
    StdResponder(const Frame &request, std::uint64_t session, Inbox &inbox)
        : m_request(request), m_session(session), m_inbox(inbox)
    {
    }
    void progress(std::vector<std::byte> payload) override { send(Kind::Progress, 0, std::move(payload)); }
    void reply(std::vector<std::byte> payload) override { send(Kind::Reply, 0, std::move(payload)); }
    void terminal(Outcome outcome, std::vector<std::byte> payload) override
    {
        if (m_ended)
            return;
        m_ended = true;
        send(Kind::Terminal, static_cast<std::uint16_t>(outcome), std::move(payload));
    }
    bool cancelled() const override
    {
        std::lock_guard lock(m_inbox.mutex);
        return m_inbox.cancelRequest == m_request.request;
    }
    std::expected<std::vector<std::byte>, Outcome> call(std::vector<std::byte> payload) override
    {
        if (m_ended)
            return std::unexpected(Outcome::Failed);
        static std::uint64_t s_nextCall = 1;
        const std::uint64_t id = s_nextCall++;
        Writer w;
        w.i64(static_cast<std::int64_t>(id));
        auto body = w.take();
        body.insert(body.end(), payload.begin(), payload.end());
        if (!send(Kind::Service, 0, std::move(body)))
            return std::unexpected(Outcome::Failed);

        std::unique_lock lock(m_inbox.mutex);
        m_inbox.ready.wait(lock, [&] {
            return m_inbox.serviceReplies.contains(id) || m_inbox.closed ||
                   m_inbox.cancelRequest == m_request.request;
        });
        const auto it = m_inbox.serviceReplies.find(id);
        if (it == m_inbox.serviceReplies.end())
            return std::unexpected(Outcome::Cancelled);
        Frame reply = std::move(it->second);
        m_inbox.serviceReplies.erase(it);
        const auto outcome = static_cast<Outcome>(reply.code);
        if (outcome != Outcome::Ok)
            return std::unexpected(outcome);
        reply.payload.erase(reply.payload.begin(), reply.payload.begin() + 8);
        return std::move(reply.payload);
    }
    bool ended() const { return m_ended; }

private:
    // A payload over kMaxPayload ends the request as Failed instead, so the stream stays usable.
    bool send(Kind kind, std::uint16_t code, std::vector<std::byte> payload)
    {
        if (m_ended && kind != Kind::Terminal)
            return false;
        if (write(Frame{kind, code, m_session, m_request.run, m_request.request, std::move(payload)}))
            return true;
        m_ended = true;
        write(Frame{Kind::Terminal, static_cast<std::uint16_t>(Outcome::Failed), m_session, m_request.run,
                    m_request.request, bytesOf("the payload is over the 64 MiB frame limit")});
        return false;
    }
    const Frame &m_request;
    std::uint64_t m_session;
    Inbox &m_inbox;
    bool m_ended = false;
};

}

void sendUncheckedFrame(const Frame &frame)
{
    write(frame);
}

int runHelper(const std::string &name, std::uint32_t protocolVersion, const RequestHandler &handler)
{
    return runHelper(name, protocolVersion, handler, {});
}

int runHelper(const std::string &name, std::uint32_t protocolVersion, const RequestHandler &onRequest,
              const RequestHandler &onEvent)
{
    protectProtocolChannel();
    write(Frame{Kind::Hello, static_cast<std::uint16_t>(protocolVersion), 0, 0, 0, bytesOf(name)});

    Inbox inbox;
    std::thread reader([&inbox] {
        Decoder decoder;
        std::byte buffer[1 << 16];
        for (;;) {
            // read() returns what has arrived; fread() would wait to fill the buffer.
#ifdef _WIN32
            const int n = ::_read(0, buffer, static_cast<unsigned>(sizeof buffer));
#else
            const auto n = ::read(0, buffer, sizeof buffer);
#endif
            if (n <= 0)
                break;
            decoder.feed(buffer, static_cast<std::size_t>(n));
            // MUST KILL: a read's frames all go in before the wake (a Cancel beside its request).
            std::lock_guard lock(inbox.mutex);
            bool arrived = false;
            while (auto frame = decoder.next()) {
                arrived = true;
                if (frame->kind == Kind::Cancel) {
                    inbox.cancelRequest = frame->request;
                } else if (frame->kind == Kind::ServiceReply) {
                    if (frame->payload.size() >= 8)
                        inbox.serviceReplies[callIdOf(*frame)] = std::move(*frame);
                } else {
                    inbox.frames.push_back(std::move(*frame));
                }
            }
            if (arrived)
                inbox.ready.notify_all();
            if (decoder.failed())
                break;
        }
        std::lock_guard lock(inbox.mutex);
        inbox.closed = true;
        inbox.ready.notify_all();
    });

    auto take = [&inbox]() -> std::optional<Frame> {
        std::unique_lock lock(inbox.mutex);
        inbox.ready.wait(lock, [&] { return !inbox.frames.empty() || inbox.closed; });
        if (inbox.frames.empty())
            return std::nullopt;
        Frame f = std::move(inbox.frames.front());
        inbox.frames.pop_front();
        return f;
    };

    int exitCode = 0;
    std::uint64_t session = 0;
    if (auto first = take(); !first || first->kind != Kind::Welcome) {
        exitCode = 3;
    } else {
        session = first->session;
        while (auto frame = take()) {
            const bool event = frame->kind == Kind::Event;
            if ((frame->kind != Kind::Request && !event) || frame->session != session)
                continue;
            StdResponder responder(*frame, session, inbox);
            if (!event)
                onRequest(*frame, responder);
            else if (onEvent)
                onEvent(*frame, responder);
            else
                responder.terminal(Outcome::Unsupported, {});
            if (!responder.ended())
                responder.terminal(Outcome::Failed, bytesOf("handler returned without a result"));
            std::lock_guard lock(inbox.mutex);
            inbox.serviceReplies.clear();
        }
    }
    // MUST KILL: the detached reader still holds &inbox; the process must exit right after.
    reader.detach();
    return exitCode;
}

}
