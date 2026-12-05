#pragma once

#include <QList>
#include <QRegularExpression>
#include <QString>

#include <optional>

namespace hikari::app::crash {

constexpr int kMaxFrames = 32;

struct Frame {
    QString module;
    quint64 offset = 0;
    // Named modules only: the load address and symbolic's debug id of the GNU build-id or PDB GUID and age.
    quint64 base = 0;
    QString debugId;
};

struct Record {
    QString type;      // a signal name, an SEH code's name or 0x… code, kFreezeType or kSlowStartType
    QString mechanism; // "signal", "seh", "watchdog" or "panic"
    QString version;
    QList<Frame> frames;
    int seconds = 0;   // a freeze only: how long the window has not answered
    QList<Frame> renderFrames; // a freeze only: the window's render thread, when it has one
    bool startup = false;      // a freeze only: before the window's first frame
    // A freeze only: what the machine did meanwhile, each left out where the platform can't tell.
    std::optional<qint64> cpuMs;         // the watched thread's CPU time
    std::optional<double> load;          // Linux: 1-minute load average per CPU at recovery
    std::optional<qint64> memoryStallMs; // Linux: time tasks stalled on memory (PSI "some")
    std::optional<int> memoryLoad;       // Windows: percent of physical memory in use at recovery
    QString diagnosis;                   // kBusy, kStarved or kBlocked; empty without cpuMs
    bool freeze() const { return mechanism == QLatin1String("watchdog"); }
    bool slowStart() const;
};

inline constexpr char kFreezeType[] = "APP_HANG";
// The type of a freeze event's second exception entry: the stack of the window's render thread.
inline constexpr char kFreezeRenderThreadType[] = "APP_HANG_RENDER_THREAD";
// A freeze before the window's first frame that ends within HangWatchdog::Config::startLimitMs.
inline constexpr char kSlowStartType[] = "APP_SLOW_START";
// A Rust panic that no bridge guard caught; the process aborts after the record is written.
inline constexpr char kRustPanicType[] = "RUST_PANIC";

inline constexpr char kBusy[] = "busy";
inline constexpr char kStarved[] = "starved";
inline constexpr char kBlocked[] = "blocked";

// Busy when the watched thread ran half the freeze; starved when it barely ran and the machine was
// short of memory or CPU; else blocked (waiting on something of ours). Empty without cpuMs.
QString diagnose(qint64 freezeMs, std::optional<qint64> cpuMs, std::optional<double> load,
                 std::optional<qint64> memoryStallMs, std::optional<int> memoryLoad);

// Writes recordPath when the process crashes; programFolder marks the program's own modules.
// A second call does nothing.
void install(const QString &recordPath, const QString &programFolder, const QString &version);
void uninstall();
bool installed();
// Writes the record of a Rust panic with the calling thread's stack, then returns; the caller aborts.
// Does nothing before install() or once a record is being written.
void recordPanic();

// nullopt for anything that is not a valid record (a field outside its set, a module path).
std::optional<Record> read(const QString &path);
// Not for use inside a signal handler.
bool write(const QString &path, const Record &record);
// Names modules as the crash handler does (any other is "other"); needs install() first.
QList<Frame> framesOf(const quintptr *addresses, int count);
const QRegularExpression &debugIdPattern();

}
