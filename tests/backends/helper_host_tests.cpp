#include "hikari/backends/helper_host.h"

#include <QCoreApplication>
#include <QDir>
#include <QElapsedTimer>
#include <QThread>
#include <gtest/gtest.h>

#include <algorithm>
#include <optional>

using namespace hikari::backends::helper;

namespace {

bool waitFor(const std::function<bool()> &done, int ms = 10'000)
{
    QElapsedTimer t;
    t.start();
    while (!done() && t.elapsed() < ms)
        QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
    return done();
}

struct Results {
    std::vector<std::expected<Event, HostError>> events;
    bool resolved() const
    {
        return !events.empty() && (!events.back() || events.back()->kind == Kind::Terminal);
    }
    HelperHost::Handler handler()
    {
        return [this](std::expected<Event, HostError> e) { events.push_back(std::move(e)); };
    }
};

std::unique_ptr<HelperHost> startHelper(QStringList args = {}, HelperHost::Limits limits = {})
{
    auto host = std::make_unique<HelperHost>(QStringLiteral(HIKARI_TEST_HELPER), args, 1, limits);
    host->start();
    return host;
}

}

class HelperHostTest : public ::testing::Test {
protected:
    static void SetUpTestSuite()
    {
        static int argc = 1;
        static char name[] = "helper_host_tests";
        static char *argv[] = {name, nullptr};
        if (!QCoreApplication::instance())
            new QCoreApplication(argc, argv);
    }
};

TEST_F(HelperHostTest, HandshakeThenRoundTrip)
{
    auto host = startHelper();
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    EXPECT_EQ(host->helperName(), QStringLiteral("test-helper"));
    EXPECT_GT(host->session(), 0u);
    Results r;
    ASSERT_TRUE(host->request(1, bytesOf("echo:hello"), r.handler()));
    ASSERT_TRUE(waitFor([&] { return r.resolved(); }));
    ASSERT_EQ(r.events.size(), 2u);
    EXPECT_EQ(textOf(r.events[0]->payload), "hello");
    EXPECT_EQ(r.events[1]->outcome, Outcome::Ok);
    EXPECT_EQ(host->outstanding(), 0u);
}

TEST_F(HelperHostTest, AHandshakeThatCameWhileTheOwnerWasBusyStillCounts)
{
    auto host = startHelper({}, HelperHost::Limits{.handshakeMs = 200});
    QThread::msleep(1500);
    QElapsedTimer t;
    t.start();
    while (host->state() == HelperHost::State::Starting && t.elapsed() < 2000)
        QCoreApplication::processEvents(QEventLoop::ExcludeSocketNotifiers, 20);
    EXPECT_EQ(host->state(), HelperHost::State::Ready);
}

TEST_F(HelperHostTest, AnEventWaitsBehindRunningWorkAndReachesTheEventHandler)
{
    auto host = startHelper({QStringLiteral("--events")});
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    std::vector<std::string> order;
    auto record = [&order](std::expected<Event, HostError> e) {
        if (e && e->kind == Kind::Reply)
            order.push_back(textOf(e->payload));
        else if (e && e->kind == Kind::Terminal)
            order.push_back(e->outcome == Outcome::Ok ? "ok" : "not ok");
    };
    ASSERT_TRUE(host->request(1, bytesOf("echo:first"), record));
    ASSERT_TRUE(host->push(2, bytesOf("saved"), record));
    ASSERT_TRUE(host->request(1, bytesOf("echo:last"), record));
    ASSERT_TRUE(waitFor([&] { return order.size() == 6; }));
    EXPECT_EQ(order, (std::vector<std::string>{"first", "ok", "event:saved", "ok", "last", "ok"}));
    EXPECT_EQ(host->outstanding(), 0u);
}

TEST_F(HelperHostTest, AHelperWithoutAnEventHandlerEndsAnEventUnsupported)
{
    auto host = startHelper();
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    Results r;
    ASSERT_TRUE(host->push(1, bytesOf("saved"), r.handler()));
    ASSERT_TRUE(waitFor([&] { return r.resolved(); }));
    ASSERT_EQ(r.events.size(), 1u);
    EXPECT_EQ(r.events[0]->outcome, Outcome::Unsupported);
}

TEST_F(HelperHostTest, APayloadOverTheFrameLimitFailsOnlyItsRequest)
{
    auto host = startHelper();
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    for (const char *command : {"huge-reply", "huge-call", "huge-terminal"}) {
        Results huge;
        ASSERT_TRUE(host->request(1, bytesOf(command), huge.handler())) << command;
        ASSERT_TRUE(waitFor([&] { return huge.resolved(); })) << command;
        ASSERT_TRUE(huge.events.back()) << command << ": the helper was lost";
        EXPECT_EQ(huge.events.back()->outcome, Outcome::Failed) << command;
        EXPECT_EQ(textOf(huge.events.back()->payload), "the payload is over the 64 MiB frame limit") << command;
        Results next;
        ASSERT_TRUE(host->request(1, bytesOf("echo:after"), next.handler())) << command;
        ASSERT_TRUE(waitFor([&] { return next.resolved(); })) << command;
        ASSERT_TRUE(next.events.back()) << command;
        EXPECT_EQ(next.events.back()->outcome, Outcome::Ok) << command;
    }
}

TEST_F(HelperHostTest, IncompatibleHelperIsRefusedBeforeAnyWork)
{
    auto host = startHelper({QStringLiteral("--version"), QStringLiteral("2")});
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Refused; }));
    Results r;
    EXPECT_EQ(host->request(1, bytesOf("echo:x"), r.handler()).error(), HostError::NotReady);
}

TEST_F(HelperHostTest, ProgressThenTerminal)
{
    auto host = startHelper();
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    Results r;
    ASSERT_TRUE(host->request(1, bytesOf("progress"), r.handler()));
    ASSERT_TRUE(waitFor([&] { return r.resolved(); }));
    ASSERT_EQ(r.events.size(), 4u);
    for (int i = 0; i < 3; ++i)
        EXPECT_EQ(r.events[i]->kind, Kind::Progress);
}

TEST_F(HelperHostTest, CrashResolvesEveryPendingRequestOnce)
{
    auto host = startHelper();
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    Results crashing, queued;
    ASSERT_TRUE(host->request(1, bytesOf("crash"), crashing.handler()));
    ASSERT_TRUE(host->request(1, bytesOf("echo:never"), queued.handler()));
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Lost; }));
    QCoreApplication::processEvents();
    ASSERT_EQ(crashing.events.size(), 1u);
    EXPECT_EQ(crashing.events[0].error(), HostError::HelperLost);
    ASSERT_EQ(queued.events.size(), 1u);
    EXPECT_EQ(queued.events[0].error(), HostError::HelperLost);
    Results after;
    EXPECT_EQ(host->request(1, bytesOf("echo:x"), after.handler()).error(), HostError::NotReady);
}

TEST_F(HelperHostTest, AHelperThatCannotStartIsLostAndItsOwnerMayDeleteItThen)
{
    auto host = std::make_unique<HelperHost>(QDir::temp().filePath(QStringLiteral("hikari-no-such-helper")),
                                             QStringList{}, 1);
    QObject::connect(host.get(), &HelperHost::lost, [&] { host.reset(); });
    host->start();
    ASSERT_TRUE(waitFor([&] { return !host; }));
    QCoreApplication::processEvents();
}

TEST_F(HelperHostTest, AHelperThatCrashesIsLostAndItsOwnerMayDeleteItThen)
{
    auto host = startHelper();
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    QObject::connect(host.get(), &HelperHost::lost, [&] { host.reset(); });
    Results crashing;
    ASSERT_TRUE(host->request(1, bytesOf("crash"), crashing.handler()));
    ASSERT_TRUE(waitFor([&] { return !host; }));
    QCoreApplication::processEvents();
    ASSERT_EQ(crashing.events.size(), 1u);
    EXPECT_EQ(crashing.events[0].error(), HostError::HelperLost);
}

TEST_F(HelperHostTest, AStoppedHelpersLateSignalsReachNeitherItNorItsReplacement)
{
    auto old = startHelper();
    ASSERT_TRUE(waitFor([&] { return old->state() == HelperHost::State::Ready; }));
    int oldLost = 0;
    QObject::connect(old.get(), &HelperHost::lost, [&] { ++oldLost; });
    old->stop();
    EXPECT_EQ(oldLost, 1);
    old->start();
    auto replacement = startHelper();
    int replacementLost = 0;
    QObject::connect(replacement.get(), &HelperHost::lost, [&] { ++replacementLost; });
    ASSERT_TRUE(waitFor([&] { return replacement->state() == HelperHost::State::Ready; }));
    waitFor([] { return false; }, 200);
    EXPECT_EQ(oldLost, 1);
    EXPECT_EQ(old->state(), HelperHost::State::Lost);
    EXPECT_EQ(replacementLost, 0);
    Results echo;
    ASSERT_TRUE(replacement->request(1, bytesOf("echo:still here"), echo.handler()));
    ASSERT_TRUE(waitFor([&] { return echo.resolved(); }));
    ASSERT_TRUE(echo.events.back());
}

TEST_F(HelperHostTest, ACrashIsLostOnceThoughQProcessSignalsItTwice)
{
    auto host = startHelper();
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    int lost = 0;
    QObject::connect(host.get(), &HelperHost::lost, [&] { ++lost; });
    Results crashing;
    ASSERT_TRUE(host->request(1, bytesOf("crash"), crashing.handler()));
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Lost; }));
    waitFor([] { return false; }, 200);
    EXPECT_EQ(lost, 1);
    EXPECT_EQ(crashing.events.size(), 1u);
}

TEST_F(HelperHostTest, CancelReachesARunningRequest)
{
    auto host = startHelper();
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    Results r;
    const auto id = host->request(1, bytesOf("wait"), r.handler());
    ASSERT_TRUE(id);
    host->cancel(*id);
    ASSERT_TRUE(waitFor([&] { return r.resolved(); }));
    EXPECT_EQ(r.events.back()->outcome, Outcome::Cancelled);
}

TEST_F(HelperHostTest, DuplicateTerminalIsRejectedAndCounted)
{
    auto host = startHelper();
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    Results r;
    ASSERT_TRUE(host->request(1, bytesOf("duplicate"), r.handler()));
    ASSERT_TRUE(waitFor([&] { return host->rejectedFrames() == 1; }));
    EXPECT_EQ(r.events.size(), 1u);
}

TEST_F(HelperHostTest, OutstandingWorkIsBounded)
{
    auto host = startHelper({}, HelperHost::Limits{.maxOutstanding = 2});
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    Results a, b, c;
    const auto first = host->request(1, bytesOf("wait"), a.handler());
    ASSERT_TRUE(first);
    ASSERT_TRUE(host->request(1, bytesOf("echo:queued"), b.handler()));
    EXPECT_EQ(host->request(1, bytesOf("echo:x"), c.handler()).error(), HostError::Busy);
    host->cancel(*first);
    ASSERT_TRUE(waitFor([&] { return a.resolved() && b.resolved(); }));
    EXPECT_TRUE(host->request(1, bytesOf("echo:x"), c.handler()));
}

TEST_F(HelperHostTest, StopEndsTheSessionAndAReplacementGetsANewOne)
{
    auto first = startHelper();
    ASSERT_TRUE(waitFor([&] { return first->state() == HelperHost::State::Ready; }));
    const auto session = first->session();
    Results r;
    ASSERT_TRUE(first->request(1, bytesOf("wait"), r.handler()));
    first->stop();
    ASSERT_EQ(r.events.size(), 1u);
    EXPECT_EQ(r.events[0].error(), HostError::HelperLost);
    auto second = startHelper();
    ASSERT_TRUE(waitFor([&] { return second->state() == HelperHost::State::Ready; }));
    EXPECT_GT(second->session(), session);
}

TEST_F(HelperHostTest, ServiceCallIsAnsweredOnceWithinItsRequest)
{
    auto host = startHelper();
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    Results r;
    std::uint64_t call = 0;
    std::string asked;
    const auto id = host->request(1, bytesOf("service:question"), [&](std::expected<Event, HostError> e) {
        if (e && e->kind == Kind::Service) {
            call = e->call;
            asked = textOf(e->payload);
        }
        r.events.push_back(std::move(e));
    });
    ASSERT_TRUE(id);
    ASSERT_TRUE(waitFor([&] { return call != 0; }));
    EXPECT_EQ(asked, "question");
    EXPECT_FALSE(host->answer(*id, call + 1, Outcome::Ok, bytesOf("wrong call")));
    EXPECT_TRUE(host->answer(*id, call, Outcome::Ok, bytesOf("answer")));
    EXPECT_FALSE(host->answer(*id, call, Outcome::Ok, bytesOf("again"))) << "answered once";
    ASSERT_TRUE(waitFor([&] { return r.resolved(); }));
    ASSERT_EQ(r.events.size(), 3u);
    EXPECT_EQ(textOf(r.events[1]->payload), "answer");
    EXPECT_EQ(r.events[2]->outcome, Outcome::Ok);
    EXPECT_FALSE(host->answer(*id, call, Outcome::Ok, {})) << "the request has ended";
}

TEST_F(HelperHostTest, ServiceFailureReachesTheHelper)
{
    auto host = startHelper();
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    Results r;
    std::optional<std::uint64_t> id;
    id = *host->request(1, bytesOf("service:x"), [&](std::expected<Event, HostError> e) {
        if (e && e->kind == Kind::Service)
            host->answer(*id, e->call, Outcome::Unsupported);
        r.events.push_back(std::move(e));
    });
    ASSERT_TRUE(waitFor([&] { return r.resolved(); }));
    EXPECT_EQ(r.events.back()->outcome, Outcome::Unsupported);
}

TEST_F(HelperHostTest, CancelReleasesAHelperWaitingOnAService)
{
    auto host = startHelper();
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    Results r;
    std::uint64_t call = 0;
    const auto id = host->request(1, bytesOf("service:never answered"), [&](std::expected<Event, HostError> e) {
        if (e && e->kind == Kind::Service)
            call = e->call;
        r.events.push_back(std::move(e));
    });
    ASSERT_TRUE(waitFor([&] { return call != 0; }));
    host->cancel(*id);
    ASSERT_TRUE(waitFor([&] { return r.resolved(); }));
    EXPECT_EQ(r.events.back()->outcome, Outcome::Cancelled);
    EXPECT_FALSE(host->answer(*id, call, Outcome::Ok, {})) << "a late answer is dropped";
    Results next;
    ASSERT_TRUE(host->request(1, bytesOf("echo:after"), next.handler()));
    ASSERT_TRUE(waitFor([&] { return next.resolved(); }));
    EXPECT_EQ(textOf(next.events[0]->payload), "after");
}

TEST_F(HelperHostTest, HelperStdoutNeverReachesTheProtocol)
{
    auto host = startHelper();
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    Results noisy, echo;
    ASSERT_TRUE(host->request(1, bytesOf("noisy"), noisy.handler()));
    ASSERT_TRUE(host->request(1, bytesOf("echo:intact"), echo.handler()));
    ASSERT_TRUE(waitFor([&] { return noisy.resolved() && echo.resolved(); }));
    EXPECT_EQ(noisy.events.back()->outcome, Outcome::Ok);
    EXPECT_EQ(textOf(echo.events[0]->payload), "intact");
    EXPECT_EQ(host->rejectedFrames(), 0u);
    ASSERT_TRUE(waitFor([&] { return host->diagnostics().contains("junk on stderr"); }));
    EXPECT_TRUE(host->diagnostics().contains("HKRI junk on stdout")) << host->diagnostics().toStdString();
}

TEST_F(HelperHostTest, DiagnosticsKeepOnlyTheNewestBytes)
{
    auto host = startHelper({}, HelperHost::Limits{.maxDiagnosticBytes = 20});
    ASSERT_TRUE(waitFor([&] { return host->state() == HelperHost::State::Ready; }));
    Results r;
    ASSERT_TRUE(host->request(1, bytesOf("noisy"), r.handler()));
    ASSERT_TRUE(waitFor([&] { return r.resolved() && host->diagnostics().trimmed().endsWith("junk on stderr"); }));
    EXPECT_LE(host->diagnostics().size(), 20);
    EXPECT_GT(host->droppedDiagnosticBytes(), 0u);
}

TEST(HelperProtocol, DecoderHandlesSplitAndMalformedInput)
{
    const auto bytes = *encode(Frame{Kind::Reply, 7, 1, 2, 3, bytesOf("payload")});
    Decoder d;
    d.feed(bytes.data(), 5);
    EXPECT_FALSE(d.next());
    d.feed(bytes.data() + 5, bytes.size() - 5);
    const auto frame = d.next();
    ASSERT_TRUE(frame);
    EXPECT_EQ(frame->code, 7);
    EXPECT_EQ(frame->request, 3u);
    EXPECT_EQ(textOf(frame->payload), "payload");
    Decoder bad;
    const std::string garbage(40, 'x');
    bad.feed(reinterpret_cast<const std::byte *>(garbage.data()), garbage.size());
    EXPECT_FALSE(bad.next());
    EXPECT_TRUE(bad.failed());
}

TEST(HelperProtocol, TheHeaderAloneStartsTheEncodedFrame)
{
    const Frame frame{Kind::Terminal, 1, 2, 3, 4, bytesOf("payload")};
    const auto header = encodeHeader(frame);
    const auto whole = encode(frame);
    ASSERT_TRUE(header);
    ASSERT_TRUE(whole);
    EXPECT_TRUE(std::equal(header->begin(), header->end(), whole->begin()));
    EXPECT_EQ(whole->size(), kHeaderSize + frame.payload.size());
    EXPECT_FALSE(encodeHeader(Frame{Kind::Reply, 0, 0, 0, 0, std::vector<std::byte>(kMaxPayload + 1)}));
}

TEST(HelperProtocol, AViewReadsABytesFieldWhereItIs)
{
    const auto payload = Writer().i32(7).str("pixels").u8(1).take();
    Reader in(payload);
    EXPECT_EQ(in.i32(), 7);
    const auto view = in.view();
    EXPECT_EQ(std::string(reinterpret_cast<const char *>(view.data()), view.size()), "pixels");
    EXPECT_GE(view.data(), payload.data());
    EXPECT_LT(view.data(), payload.data() + payload.size());
    EXPECT_EQ(in.u8(), 1);
    EXPECT_TRUE(in.atEnd());
    EXPECT_TRUE(in.view().empty());
    EXPECT_FALSE(in.ok());
}
