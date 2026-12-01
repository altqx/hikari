#pragma once

#include "hikari/application/edit_session.h"
#include "hikari/application/problems.h"
#include "hikari/core/document.h"

#include <cstdint>
#include <map>
#include <optional>
#include <string_view>
#include <utility>
#include <vector>

namespace hikari::app {

// One Information problem on each graph Line per bypassed node, squiggling the node's id.
std::vector<application::Problem> effectsProblems(const core::Document &document);

// The built-in "effects" source: keeps every open Document's effects problems current.
class EffectsProblems {
public:
    static constexpr std::string_view kSource = "effects";

    explicit EffectsProblems(application::Problems &problems) : m_problems(problems) {}

    // Sets again each Document whose revision moved; forgets the closed ones.
    void sync(const std::vector<std::pair<application::DocumentId, const application::EditSession *>> &open);

private:
    struct Seen {
        std::optional<std::uint64_t> revision;
        std::vector<application::Problem> problems;
    };
    application::Problems &m_problems;
    std::map<std::uint64_t, Seen> m_seen;
};

}
