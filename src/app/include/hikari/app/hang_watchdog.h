#pragma once

#include "hikari/app/crash_record.h"

#include <QObject>
#include <QString>
#include <QTimer>

class QQuickWindow;

#include <atomic>
#include <condition_variable>
#include <memory>
#include <mutex>
#include <optional>
#include <thread>

namespace hikari::app {

class HangWatchdog : public QObject {
    Q_OBJECT
public:
    struct Config {
        QString recordPath;
        QString version;
        int thresholdMs = 10000;
        int tickMs = 1000;
        // Before the first frame a stall is a slow start until it lasts this long; then it is a freeze.
        int startLimitMs = 120000;
    };

    // Construct on the thread to watch; watching starts at once.
    explicit HangWatchdog(Config config, QObject *parent = nullptr);
    ~HangWatchdog() override;

    // The main window: its render thread's stack goes into freeze records, and its first frame ends the start.
    void watchWindow(QQuickWindow *window);
    // Call on a window's render thread so a freeze record keeps its stack too; cheap to repeat, and
    // the latest render thread wins. Ignored on the watched thread (a non-threaded render loop).
    void recordRenderThread();
    // Call on that render thread before it ends.
    void forgetRenderThread();
    // From any thread; stalls before it are the start's (kSlowStartType until startLimitMs).
    void firstFrameShown() { m_shown.store(true); }

signals:
    // The watched thread answers again after `record.seconds` stuck; a freeze or a slow start.
    void recovered(const hikari::app::crash::Record &record);

private:
    struct Thread;
    struct Stacks;
    struct Sample {
        qint64 at = 0;
        std::optional<qint64> cpuNs;
        std::optional<qint64> memoryStallUs;
    };
    void watch();
    Sample sample(qint64 at) const;
    void measure(crash::Record &record, const Sample &from, qint64 now) const;
    QString typeFor(bool startup, qint64 stuckMs) const;
    QList<crash::Frame> captureStack(Thread &thread);

    Config m_config;
    std::unique_ptr<Stacks> m_stacks;
    std::unique_ptr<Thread> m_watched;
    std::unique_ptr<Thread> m_render;
    std::atomic<std::thread::id> m_renderId;
    std::atomic<bool> m_shown{false};
    QTimer m_heartbeat;
    std::atomic<qint64> m_beat;
    std::mutex m_mutex;
    std::condition_variable m_wake;
    bool m_stop = false;
    std::thread m_thread;
};

}
