#pragma once

#include <string>

namespace hikari::perf {

enum class ScriptKind {
    // Mixed tags, long lines, comments and hidden blocks, one Line per second.
    Mixed,
    // \k syllables on every Line, as a karaoke timing file has.
    Karaoke,
};

// The same bytes for the same arguments on every host.
std::string generatedAss(int lines, ScriptKind kind);

}
