#pragma once

#include "hikari/application/karaoke_layout.h"

#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace hikari::application {

struct LinePlacement {
    int align = 2;
    std::optional<std::pair<double, double>> pos;
    std::string rawWithoutPosition;
};

struct PieceMetrics {
    double width = 0, height = 0;
    double originX = 0, originY = 0;
};

struct PiecePlace {
    double x = 0, y = 0;
};

// The first \an, and the first \pos or \move's start, of a Line's override blocks; and its text
// with every \pos and \move taken out.
LinePlacement linePlacement(std::string_view text, int styleAlign);

// A karaoke layout of an ordinary Line, as a typesetting graph reads it: its units are placed
// at its \pos (or \move's start) by its \an, its raw text has no \pos or \move, and a Line with no
// karaoke tags is one syllable spanning the Line, blank only when it holds only spaces.
void placeTypesettingLine(karaoke_layout::Line &line);

// Natural layout place (x, y) of each piece in a built Line, matching karaskel's alignment
// and \pos placement so shadow-moved pieces can subtract their in-line place.
std::vector<PiecePlace> builtPiecePlaces(std::span<const PieceMetrics> pieces, const karaoke_layout::Line &line,
                                         std::string_view emitTags, double playResX, double playResY);

}
