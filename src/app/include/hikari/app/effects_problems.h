#pragma once

#include "hikari/application/edit_session.h"
#include "hikari/application/problems.h"
#include "hikari/core/document.h"

#include <cstdint>
#include <map>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace hikari::app {

// One Information problem per bypassed node in a graph Line, squiggling the node's id; none for other Lines.
std::vector<application::Problem> graphLineProblems(const core::LineRecord &line);

// The built-in "effects" source: keeps every open Document's effects problems current.
class EffectsProblems {
public:
    static constexpr std::string_view kSource = "effects";

    explicit EffectsProblems(application::Problems &problems) : m_problems(problems) {}

    // Sets again each Document whose revision moved; forgets the closed ones.
    void sync(const std::vector<std::pair<application::DocumentId, const application::EditSession *>> &open);

private:
    struct Seen {
        struct Line {
            std::u8string text;
            std::vector<application::Problem> problems;
        };
        std::optional<std::uint64_t> revision;
        std::vector<application::Problem> problems;
        std::map<std::uint64_t, Line> lines;
    };
    application::Problems &m_problems;
    std::map<std::uint64_t, Seen> m_seen;
};

}
