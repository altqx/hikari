#include "snippet_walk.h"

#include <algorithm>

namespace hikari::ui {

namespace snippet = core::snippet;

namespace {

QVariantMap range(snippet::Place place)
{
    return {{QStringLiteral("from"), static_cast<int>(place.from)}, {QStringLiteral("to"), static_cast<int>(place.to)}};
}

}

SnippetWalk::SnippetWalk(QObject *parent)
    : QObject(parent)
{
}

void SnippetWalk::set(std::optional<snippet::Walk> walk)
{
    const bool was = active();
    m_walk = std::move(walk);
    if (was != active())
        emit activeChanged();
}

QVariantMap SnippetWalk::begin(const QString &text, int at, const QString &insert)
{
    const snippet::Expansion expansion = snippet::expand(insert.toStdU16String());
    const auto start = static_cast<qsizetype>(std::max(0, at));
    if (text.mid(start, static_cast<qsizetype>(expansion.text.size())).toStdU16String() != expansion.text) {
        set(std::nullopt);
        return {};
    }
    set(snippet::Walk::begin(text.toStdU16String(), static_cast<std::size_t>(start), expansion));
    return m_walk ? range(m_walk->current()) : QVariantMap{};
}

QVariantMap SnippetWalk::next()
{
    if (!m_walk)
        return {};
    const snippet::Place place = m_walk->next();
    if (m_walk->atLast())
        set(std::nullopt);
    return range(place);
}

QVariantMap SnippetWalk::previous()
{
    return m_walk ? range(m_walk->previous()) : QVariantMap{};
}

QVariantMap SnippetWalk::edited(const QString &text, int caret)
{
    if (!m_walk)
        return {};
    switch (m_walk->edited(text.toStdU16String(), static_cast<std::size_t>(std::max(0, caret)))) {
    case snippet::Walk::After::Followed:
        return {};
    case snippet::Walk::After::Ended:
        set(std::nullopt);
        return {};
    case snippet::Walk::After::Mirrored:
        return {{QStringLiteral("text"), QString::fromStdU16String(m_walk->text())},
                {QStringLiteral("caret"), static_cast<int>(m_walk->caret())}};
    }
    return {};
}

void SnippetWalk::pressedAt(int position)
{
    if (m_walk && (position < 0 || !m_walk->covers(static_cast<std::size_t>(position))))
        set(std::nullopt);
}

void SnippetWalk::end()
{
    set(std::nullopt);
}

}
