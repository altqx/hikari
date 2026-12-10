#include "freed_memory.h"

#include <QCoreApplication>
#include <QElapsedTimer>
#include <QLoggingCategory>
#include <QPointer>
#include <QThreadPool>
#include <QTimer>

#if defined(__GLIBC__)
#include <malloc.h>

#include <cstdio>
#include <cstdlib>
#include <string_view>
#endif

namespace hikari::ui::freed_memory {

namespace {

Q_LOGGING_CATEGORY(lcMemory, "hikari.memory")

void trim()
{
#if defined(__GLIBC__)
    QElapsedTimer took;
    took.start();
    malloc_trim(0);
    qCDebug(lcMemory) << "freed memory returned in" << took.nsecsElapsed() / 1000 << "us";
#endif
}

std::function<void()> &giveBack()
{
    static std::function<void()> f = trim;
    return f;
}

}

void capArenas(int max)
{
#if defined(__GLIBC__)
    mallopt(M_ARENA_MAX, max);
#else
    (void)max;
#endif
}

int arenas()
{
#if defined(__GLIBC__)
    char *text = nullptr;
    std::size_t size = 0;
    FILE *out = open_memstream(&text, &size);
    if (!out)
        return 0;
    malloc_info(0, out);
    std::fclose(out);
    const std::string_view info(text, size);
    int count = 0;
    for (auto at = info.find("<heap nr="); at != std::string_view::npos; at = info.find("<heap nr=", at + 1))
        ++count;
    std::free(text);
    return count;
#else
    return 0;
#endif
}

void logArenas()
{
    qCDebug(lcMemory) << "malloc arenas:" << arenas();
}

void returnSoon()
{
    static QPointer<QTimer> timer;
    if (!timer) {
        timer = new QTimer(QCoreApplication::instance());
        timer->setSingleShot(true);
        timer->setInterval(2000);
        QObject::connect(timer, &QTimer::timeout, [] { QThreadPool::globalInstance()->start(giveBack()); });
    }
    timer->start();
}

void setReturn(std::function<void()> f)
{
    giveBack() = f ? std::move(f) : std::function<void()>(trim);
}

}
