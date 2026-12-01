#include "hikari/core/snippet.h"

#include <algorithm>
#include <map>

namespace hikari::core::snippet {

namespace {

struct Node {
    std::u16string text;
    int number = -1;
    bool hasDefault = false;
    std::vector<Node> children;
};

bool isDigit(char16_t c)
{
    return c >= u'0' && c <= u'9';
}

std::optional<Node> stopAt(std::u16string_view in, std::size_t &i);

// Up to the end, or past the '}' that closes a default.
bool parse(std::u16string_view in, std::size_t &i, bool inDefault, std::vector<Node> &out)
{
    const auto literal = [&out](char16_t c) {
        if (out.empty() || out.back().number >= 0)
            out.emplace_back();
        out.back().text += c;
    };
    while (i < in.size()) {
        const char16_t c = in[i];
        if (c == u'\\' && i + 1 < in.size() && (in[i + 1] == u'$' || in[i + 1] == u'}')) {
            literal(in[i + 1]);
            i += 2;
            continue;
        }
        if (inDefault && c == u'}') {
            ++i;
            return true;
        }
        if (c == u'$') {
            if (auto stop = stopAt(in, i)) {
                out.push_back(std::move(*stop));
                continue;
            }
        }
        literal(c);
        ++i;
    }
    return !inDefault;
}

std::optional<Node> stopAt(std::u16string_view in, std::size_t &i)
{
    std::size_t j = i + 1;
    const bool braced = j < in.size() && in[j] == u'{';
    if (braced)
        ++j;
    Node node;
    const std::size_t digits = j;
    for (node.number = 0; j < in.size() && isDigit(in[j]); ++j)
        node.number = std::min(node.number * 10 + (in[j] - u'0'), 1000);
    if (j == digits)
        return std::nullopt;
    if (braced) {
        if (j < in.size() && in[j] == u':') {
            ++j;
            node.hasDefault = true;
            if (!parse(in, j, true, node.children))
                return std::nullopt;
        } else if (j < in.size() && in[j] == u'}') {
            ++j;
        } else {
            return std::nullopt;
        }
    }
    i = j;
    return node;
}

int rank(int number)
{
    return number == 0 ? 1001 : number;
}

enum class Moved { Inside, Kept, Gone };

// A live place takes text typed at its edges; any other place lets it fall outside.
Moved move(Place &p, std::size_t a, std::size_t removed, std::size_t added, bool live)
{
    const std::size_t b = a + removed;
    const auto shifted = [&](std::size_t at) { return at + added - removed; };
    const bool inside = p.from <= a && b <= p.to && (live || removed > 0 || (a != p.from && a != p.to));
    if (inside) {
        p.to = shifted(p.to);
        return Moved::Inside;
    }
    if (b <= p.from) {
        p.from = shifted(p.from);
        p.to = shifted(p.to);
    } else if (a >= p.to) {
    } else if (a <= p.from && b >= p.to) {
        return Moved::Gone;
    } else if (a < p.from) {
        p.from = a + added;
        p.to = shifted(p.to);
    } else {
        p.to = a;
    }
    return Moved::Kept;
}

class Renderer {
public:
    explicit Renderer(const std::vector<Node> &nodes) { findDefaults(nodes); }

    Expansion run(const std::vector<Node> &nodes)
    {
        emit(nodes);
        Expansion out{std::move(m_text), {}};
        for (auto &[number, places] : m_places)
            out.stops.push_back({number, std::move(places)});
        std::ranges::sort(out.stops, {}, [](const Stop &s) { return rank(s.number); });
        if (out.stops.empty() || out.stops.back().number != 0)
            out.stops.push_back({0, {{out.text.size(), out.text.size()}}});
        return out;
    }

private:
    void findDefaults(const std::vector<Node> &nodes)
    {
        for (const Node &node : nodes) {
            if (node.number < 0)
                continue;
            if (node.hasDefault && !m_defaults.contains(node.number))
                m_defaults.emplace(node.number, &node);
            findDefaults(node.children);
        }
    }

    std::u16string plain(int number, int depth) const
    {
        const auto found = m_defaults.find(number);
        if (found == m_defaults.end() || depth > 10)
            return {};
        std::u16string out;
        for (const Node &child : found->second->children)
            out += child.number < 0 ? child.text : plain(child.number, depth + 1);
        return out;
    }

    bool primary(const Node &node) const
    {
        const auto found = m_defaults.find(node.number);
        return found == m_defaults.end() ? !m_places.contains(node.number) : found->second == &node;
    }

    void emit(const std::vector<Node> &nodes)
    {
        for (const Node &node : nodes) {
            if (node.number < 0) {
                m_text += node.text;
                continue;
            }
            const std::size_t from = m_text.size();
            const bool first = primary(node);
            if (first)
                emit(node.children);
            else
                m_text += plain(node.number, 0);
            auto &places = m_places[node.number];
            const Place place{from, m_text.size()};
            if (first)
                places.insert(places.begin(), place);
            else
                places.push_back(place);
        }
    }

    std::map<int, const Node *> m_defaults;
    std::map<int, std::vector<Place>> m_places;
    std::u16string m_text;
};

}

Expansion expand(std::u16string_view insert)
{
    std::vector<Node> nodes;
    std::size_t i = 0;
    parse(insert, i, false, nodes);
    return Renderer(nodes).run(nodes);
}

std::optional<Walk> Walk::begin(std::u16string text, std::size_t at, const Expansion &expansion)
{
    if (expansion.stops.size() < 2 || at + expansion.text.size() > text.size())
        return std::nullopt;
    Walk walk;
    walk.m_text = std::move(text);
    walk.m_stops = expansion.stops;
    for (Stop &stop : walk.m_stops)
        for (Place &place : stop.places) {
            place.from += at;
            place.to += at;
        }
    walk.m_extent = {at, at + expansion.text.size()};
    walk.m_caret = walk.current().to;
    return walk;
}

Place Walk::next()
{
    if (!atLast())
        ++m_index;
    return current();
}

Place Walk::previous()
{
    if (m_index > 0)
        --m_index;
    return current();
}

bool Walk::covers(std::size_t position) const
{
    return m_extent.from <= position && position <= m_extent.to;
}

bool Walk::removesTheSnippet(const Edit &edit) const
{
    const std::size_t a = edit.at, b = edit.at + edit.removed;
    if (edit.removed == 0)
        return false;
    for (const Place &place : m_stops[m_index].places)
        if (place.from <= a && b <= place.to)
            return false;
    const Place all = m_extent;
    return all.from == all.to ? a < all.from && b > all.to : a <= all.from && b >= all.to;
}

Walk::After Walk::edited(std::u16string text, std::size_t caret)
{
    if (text == m_text)
        return After::Followed;
    const std::size_t oldSize = m_text.size(), newSize = text.size();
    caret = std::min(caret, newSize);
    std::size_t suffix = 0;
    for (const std::size_t most = std::min(oldSize, newSize - caret);
         suffix < most && m_text[oldSize - 1 - suffix] == text[newSize - 1 - suffix];)
        ++suffix;
    std::size_t prefix = 0;
    for (const std::size_t most = std::min(oldSize, newSize) - suffix; prefix < most && m_text[prefix] == text[prefix];)
        ++prefix;
    const Edit edit{prefix, oldSize - suffix - prefix, newSize - suffix - prefix};

    if (removesTheSnippet(edit))
        return After::Ended;

    m_text = std::move(text);
    m_caret = caret;
    const int current = m_stops[m_index].number;
    const std::optional<std::size_t> source = follow(edit);
    if (m_stops.back().places.empty())
        return After::Ended;
    dropEmptyStops(current);
    if (m_stops.size() < 2)
        return After::Ended;
    return source && mirror(*source) ? After::Mirrored : After::Followed;
}

std::optional<std::size_t> Walk::follow(const Edit &edit)
{
    move(m_extent, edit.at, edit.removed, edit.added, true);
    std::optional<std::size_t> source;
    for (std::size_t s = 0; s < m_stops.size(); ++s) {
        const bool live = s == m_index;
        std::vector<Place> kept;
        for (Place place : m_stops[s].places) {
            const Moved moved = move(place, edit.at, edit.removed, edit.added, live);
            if (moved == Moved::Gone)
                continue;
            if (live && moved == Moved::Inside && !source)
                source = kept.size();
            kept.push_back(place);
        }
        m_stops[s].places = std::move(kept);
    }
    return source;
}

void Walk::dropEmptyStops(int current)
{
    std::erase_if(m_stops, [](const Stop &stop) { return stop.places.empty(); });
    m_index = 0;
    while (m_index + 1 < m_stops.size() && rank(m_stops[m_index].number) < rank(current))
        ++m_index;
}

bool Walk::mirror(std::size_t source)
{
    bool changed = false;
    for (std::size_t k = 0; k < m_stops[m_index].places.size(); ++k) {
        if (k == source)
            continue;
        const Place from = m_stops[m_index].places[source], to = m_stops[m_index].places[k];
        const std::u16string wanted = m_text.substr(from.from, from.to - from.from);
        if (m_text.compare(to.from, to.to - to.from, wanted) == 0)
            continue;
        const Edit edit{to.from, to.to - to.from, wanted.size()};
        m_text.replace(to.from, to.to - to.from, wanted);
        if (m_caret >= to.to)
            m_caret = m_caret + edit.added - edit.removed;
        follow(edit);
        changed = true;
    }
    return changed;
}

}
