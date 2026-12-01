#pragma once

// Text and positions are UTF-16 code units.

#include <cstddef>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace hikari::core::snippet {

struct Place {
    std::size_t from = 0;
    std::size_t to = 0;
    bool operator==(const Place &) const = default;
};

// places.front() holds the default and any stops nested in it; the other places mirror its text.
struct Stop {
    int number = 0;
    std::vector<Place> places;
    bool operator==(const Stop &) const = default;
};

// stops are in walk order: $1 up to $9, then $0, or an empty stop at the end without one.
struct Expansion {
    std::u16string text;
    std::vector<Stop> stops;
};

// $N, ${N} and ${N:default}, where a default may hold more stops. \$ and \} are literal, and so is a $ that starts
// no stop. Every place of a number shows the first default given for it.
Expansion expand(std::u16string_view insert);

class Walk {
public:
    // Over an expansion put in text at `at`; nullopt when it has no stop before its last.
    static std::optional<Walk> begin(std::u16string text, std::size_t at, const Expansion &expansion);

    const std::u16string &text() const { return m_text; }
    const std::vector<Stop> &stops() const { return m_stops; }
    Place current() const { return m_stops[m_index].places.front(); }
    bool atLast() const { return m_index + 1 == m_stops.size(); }
    Place next();
    Place previous();

    enum class After { Followed, Mirrored, Ended };
    // The field's text after an edit, with the caret after it. Mirrored: text() and caret() carry the
    // current stop's text into its mirrors and are what the field shows next.
    After edited(std::u16string text, std::size_t caret);
    std::size_t caret() const { return m_caret; }
    bool covers(std::size_t position) const;

private:
    struct Edit {
        std::size_t at = 0;
        std::size_t removed = 0;
        std::size_t added = 0;
    };
    bool removesTheSnippet(const Edit &edit) const;
    // The place of the current stop that took the edit, if one did.
    std::optional<std::size_t> follow(const Edit &edit);
    bool mirror(std::size_t source);
    void dropEmptyStops(int current);

    std::u16string m_text;
    std::vector<Stop> m_stops;
    Place m_extent;
    std::size_t m_index = 0;
    std::size_t m_caret = 0;
};

}
