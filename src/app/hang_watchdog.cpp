#include "hikari/app/hang_watchdog.h"

#include <QFile>
#include <QQuickWindow>
#include <QThread>

#include <chrono>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <thread>
#include <vector>

#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#else
#include <cerrno>
#include <csignal>
#include <execinfo.h>
#include <pthread.h>
#include <time.h>
#endif

namespace hikari::app {

namespace {

qint64 nowMs()
{
    return std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now().time_since_epoch())
        .count();
}

constexpr qint64 kRewriteMs = 5000;

std::optional<qint64> memoryStallUs()
{
#ifdef Q_OS_LINUX
    QFile pressure(QStringLiteral("/proc/pressure/memory"));
    if (!pressure.open(QIODevice::ReadOnly))
        return std::nullopt;
    const QByteArray some = pressure.readLine();
    const qsizetype at = some.indexOf("total=");
    bool ok = false;
    const qint64 total = at < 0 ? 0 : some.mid(at + 6).trimmed().toLongLong(&ok);
    return some.startsWith("some ") && ok ? std::optional(total) : std::nullopt;
#else
    return std::nullopt;
#endif
}

std::optional<double> loadPerCpu()
{
#ifdef Q_OS_LINUX
    double load = 0;
    const unsigned cpus = std::thread::hardware_concurrency();
    if (cpus == 0 || getloadavg(&load, 1) != 1)
        return std::nullopt;
    return std::round(load / cpus * 100) / 100;
#else
    return std::nullopt;
#endif
}

std::optional<int> memoryLoad()
{
#ifdef _WIN32
    MEMORYSTATUSEX status{};
    status.dwLength = sizeof status;
    if (!GlobalMemoryStatusEx(&status))
        return std::nullopt;
    return int(status.dwMemoryLoad);
#else
    return std::nullopt;
#endif
}

#ifndef _WIN32

int stackSignal()
{
    return SIGRTMIN + 7;
}

constexpr int kRoom = crash::kMaxFrames + 2;
void *g_stack[kRoom];
std::atomic<int> g_count{-1};

void onStackSignal(int)
{
    const int saved = errno;
    g_count.store(backtrace(g_stack, kRoom));
    errno = saved;
}

#endif

}

#ifdef _WIN32

struct HangWatchdog::Thread {
    HANDLE handle = nullptr;
    quintptr stackBase = 0;
    Thread()
        : handle(OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, FALSE,
                            GetCurrentThreadId())),
          stackBase(reinterpret_cast<quintptr>(reinterpret_cast<NT_TIB *>(NtCurrentTeb())->StackBase))
    {
    }
    ~Thread()
    {
        if (handle)
            CloseHandle(handle);
    }
    std::optional<qint64> cpuNs() const
    {
        FILETIME created, exited, kernel, user;
        if (!handle || !GetThreadTimes(handle, &created, &exited, &kernel, &user))
            return std::nullopt;
        const auto ticks = [](const FILETIME &t) { return (qint64(t.dwHighDateTime) << 32) | t.dwLowDateTime; };
        return (ticks(kernel) + ticks(user)) * 100;
    }
};

// The stack is copied and unwound after the thread resumes: the unwinder may take locks
// the suspended thread holds (the QML JIT's dynamic function tables).
struct HangWatchdog::Stacks {
    std::vector<char> copy = std::vector<char>(1024 * 1024);
};

#else

struct HangWatchdog::Thread {
    pthread_t handle = pthread_self();
    clockid_t clock{};
    bool hasClock = pthread_getcpuclockid(handle, &clock) == 0;
    std::optional<qint64> cpuNs() const
    {
        timespec spent{};
        if (!hasClock || clock_gettime(clock, &spent) != 0)
            return std::nullopt;
        return qint64(spent.tv_sec) * 1000000000 + spent.tv_nsec;
    }
};

struct HangWatchdog::Stacks {
    struct sigaction previous{};
};

#endif

HangWatchdog::HangWatchdog(Config config, QObject *parent)
    : QObject(parent), m_config(std::move(config)), m_stacks(std::make_unique<Stacks>()),
      m_watched(std::make_unique<Thread>()), m_beat(nowMs())
{
#ifndef _WIN32
    // glibc's first backtrace() call loads libgcc, which a signal handler must not do.
    void *warm[1];
    backtrace(warm, 1);
    struct sigaction action {};
    action.sa_handler = onStackSignal;
    action.sa_flags = SA_RESTART;
    sigemptyset(&action.sa_mask);
    sigaction(stackSignal(), &action, &m_stacks->previous);
#endif
    m_heartbeat.setInterval(m_config.tickMs);
    connect(&m_heartbeat, &QTimer::timeout, this, [this] { m_beat.store(nowMs()); });
    m_heartbeat.start();
    m_thread = std::thread([this] { watch(); });
}

HangWatchdog::~HangWatchdog()
{
    {
        std::lock_guard lock(m_mutex);
        m_stop = true;
    }
    m_wake.notify_all();
    m_thread.join();
#ifndef _WIN32
    sigaction(stackSignal(), &m_stacks->previous, nullptr);
#endif
}

void HangWatchdog::recordRenderThread()
{
    const std::thread::id self = std::this_thread::get_id();
    if (m_renderId.load(std::memory_order_relaxed) == self || thread() == QThread::currentThread())
        return;
    std::lock_guard lock(m_mutex);
    m_render = std::make_unique<Thread>();
    m_renderId.store(self);
}

void HangWatchdog::forgetRenderThread()
{
    if (m_renderId.load() != std::this_thread::get_id())
        return;
    std::lock_guard lock(m_mutex);
    m_render.reset();
    m_renderId.store({});
}

void HangWatchdog::watchWindow(QQuickWindow *window)
{
    connect(window, &QQuickWindow::beforeSynchronizing, this, [this] { recordRenderThread(); }, Qt::DirectConnection);
    connect(window, &QQuickWindow::sceneGraphInvalidated, this, [this] { forgetRenderThread(); }, Qt::DirectConnection);
    connect(window, &QQuickWindow::frameSwapped, this, [this] { firstFrameShown(); },
            Qt::ConnectionType(Qt::DirectConnection | Qt::SingleShotConnection));
}

QString HangWatchdog::typeFor(bool startup, qint64 stuckMs) const
{
    return QLatin1String(startup && stuckMs < m_config.startLimitMs ? crash::kSlowStartType : crash::kFreezeType);
}

HangWatchdog::Sample HangWatchdog::sample(qint64 at) const
{
    return {at, m_watched->cpuNs(), memoryStallUs()};
}

void HangWatchdog::measure(crash::Record &record, const Sample &from, qint64 now) const
{
    const Sample to = sample(now);
    record.cpuMs = from.cpuNs && to.cpuNs ? std::optional((*to.cpuNs - *from.cpuNs) / 1000000) : std::nullopt;
    record.memoryStallMs = from.memoryStallUs && to.memoryStallUs
                               ? std::optional((*to.memoryStallUs - *from.memoryStallUs) / 1000)
                               : std::nullopt;
    record.load = loadPerCpu();
    record.memoryLoad = memoryLoad();
    record.diagnosis = crash::diagnose(now - from.at, record.cpuMs, record.load, record.memoryStallMs, record.memoryLoad);
}

void HangWatchdog::watch()
{
    bool frozen = false;
    qint64 frozenFrom = 0;
    qint64 written = 0;
    qint64 last = nowMs();
    qint64 lastBeat = m_beat.load();
    Sample beforeFreeze = sample(last);
    crash::Record record;
    std::unique_lock lock(m_mutex);
    while (!m_wake.wait_for(lock, std::chrono::milliseconds(m_config.tickMs), [this] { return m_stop; })) {
        const qint64 now = nowMs();
        // Slept far past the tick: the system was suspended, not the window's thread stuck.
        if (now - last > 5 * qint64(m_config.tickMs) && !frozen)
            m_beat.store(now);
        last = now;
        const qint64 beat = m_beat.load();
        if (!frozen) {
            if (beat != lastBeat) {
                lastBeat = beat;
                beforeFreeze = sample(now);
            }
            if (now - beat < m_config.thresholdMs)
                continue;
            frozen = true;
            frozenFrom = beat;
            record = {QLatin1String(crash::kFreezeType), QStringLiteral("watchdog"), m_config.version,
                      captureStack(*m_watched), int((now - beat) / 1000)};
            if (m_render)
                record.renderFrames = captureStack(*m_render);
            record.startup = !m_shown.load();
            record.type = typeFor(record.startup, now - beat);
            measure(record, beforeFreeze, now);
            crash::write(m_config.recordPath, record);
            written = now;
        } else if (beat > frozenFrom) {
            frozen = false;
            QFile::remove(m_config.recordPath);
            record.seconds = std::max(int((beat - frozenFrom) / 1000), m_config.thresholdMs / 1000);
            record.type = typeFor(record.startup, beat - frozenFrom);
            measure(record, beforeFreeze, now);
            QMetaObject::invokeMethod(this, [this, record] { emit recovered(record); }, Qt::QueuedConnection);
        } else if (now - written >= kRewriteMs) {
            record.seconds = int((now - frozenFrom) / 1000);
            record.type = typeFor(record.startup, now - frozenFrom);
            measure(record, beforeFreeze, now);
            crash::write(m_config.recordPath, record);
            written = now;
        }
    }
}

#ifdef _WIN32

QList<crash::Frame> HangWatchdog::captureStack(Thread &t)
{
#if defined(_M_X64)
    std::vector<char> &copy = m_stacks->copy;
    if (!t.handle || SuspendThread(t.handle) == DWORD(-1))
        return {};
    CONTEXT context{};
    context.ContextFlags = CONTEXT_FULL;
    const bool ok = GetThreadContext(t.handle, &context);
    const quintptr top = context.Rsp;
    std::size_t size = 0;
    if (ok && top < t.stackBase) {
        size = std::min<std::size_t>(t.stackBase - top, copy.size());
        std::memcpy(copy.data(), reinterpret_cast<const void *>(top), size);
    }
    ResumeThread(t.handle);
    if (!ok || size < 8)
        return {};
    const quintptr copyAt = reinterpret_cast<quintptr>(copy.data());
    const auto rebase = [&](DWORD64 &value) {
        if (value >= top && value < top + size)
            value = value - top + copyAt;
    };
    for (std::size_t at = 0; at + 8 <= size; at += 8)
        rebase(*reinterpret_cast<DWORD64 *>(copy.data() + at));
    for (DWORD64 *reg : {&context.Rsp, &context.Rbp, &context.Rax, &context.Rbx, &context.Rcx, &context.Rdx,
                         &context.Rsi, &context.Rdi, &context.R8, &context.R9, &context.R10, &context.R11,
                         &context.R12, &context.R13, &context.R14, &context.R15})
        rebase(*reg);
    const auto inCopy = [&](DWORD64 at) { return at >= copyAt && at + 8 <= copyAt + size; };
    quintptr addresses[crash::kMaxFrames];
    int n = 0;
    while (n < crash::kMaxFrames && context.Rip && inCopy(context.Rsp)) {
        addresses[n++] = context.Rip;
        DWORD64 imageBase = 0;
        PRUNTIME_FUNCTION function = RtlLookupFunctionEntry(context.Rip, &imageBase, nullptr);
        if (!function) {
            // A leaf: its return address is on top of the stack.
            context.Rip = *reinterpret_cast<DWORD64 *>(context.Rsp);
            context.Rsp += 8;
            continue;
        }
        void *handlerData = nullptr;
        DWORD64 establisher = 0;
        RtlVirtualUnwind(UNW_FLAG_NHANDLER, imageBase, context.Rip, function, &context, &handlerData, &establisher,
                         nullptr);
    }
    return crash::framesOf(addresses, n);
#else
    return {};
#endif
}

#else

QList<crash::Frame> HangWatchdog::captureStack(Thread &t)
{
    g_count.store(-1);
    if (pthread_kill(t.handle, stackSignal()) != 0)
        return {};
    for (int i = 0; i < 200 && g_count.load() < 0; ++i)
        QThread::msleep(5);
    const int n = g_count.load();
    if (n <= 2)
        return {};
    // The first two are the handler and the signal trampoline.
    quintptr addresses[kRoom];
    for (int i = 2; i < n; ++i)
        addresses[i - 2] = reinterpret_cast<quintptr>(g_stack[i]);
    return crash::framesOf(addresses, n - 2);
}

#endif

}
