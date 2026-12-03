#pragma once

#include "hikari/application/karaoke_layout.h"
#include "hikari/application/node_effects.h"

#include <cstddef>
#include <string>
#include <string_view>

namespace hikari::application::node_source_tags {

enum class SourceUnit { Line, Syl, Char, Furi };

struct SourceTagValues {
    NodePoint position;
    NodePoint origin;
    NodeColour primary;
    NodeColour secondary;
    NodeColour outline;
    NodeColour back;
    double primaryAlpha = 0;
    double secondaryAlpha = 0;
    double outlineAlpha = 0;
    double backAlpha = 0;
    double size = 0;
    double scaleX = 100;
    double scaleY = 100;
    double rotation = 0;
    double alignment = 2;
    bool hasPosition = false;
};

// Source override tags carried by a unit: the source Line's first override block plus inline tags
// falling inside the unit, with karaoke timing tags (\k, \K, \kf, \ko, \kt) dropped.
std::string unitSourceTags(std::string_view lineText, SourceUnit unit, int sylIndex, std::string_view sylRaw,
                           std::size_t charByteOffset);

// Writes surviving source tags before graphTags. Graph tags win on conflicts (same tag, \pos/\move,
// \fad/\fade, \clip/\iclip of the same kind, and matching tags inside a source \t; empty \t drops).
std::string mergeSourceAndGraphTags(std::string_view sourceTags, std::string_view graphTags);

// Reads the unit's effective values from sourceTags, falling back to style and (unitX, unitY).
SourceTagValues readSourceTags(std::string_view sourceTags, const karaoke_layout::StyleInfo &style, double unitX,
                               double unitY);

}
