#pragma once

#include "hikari/application/node_catalogue.h"
#include "hikari/json/json.h"

#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <vector>

namespace hikari::application {

enum class TagValueKind { Number, Integer, Alpha, Colour, Point, Clip, Font, Style, Raw, Fade7 };

struct TagSpec {
    std::string_view name;
    TagValueKind kind;
    std::string_view unit;
    std::optional<double> minimum;
    std::optional<double> maximum;
    double numberDefault = 0;
};

std::span<const TagSpec> nodeTagSpecs();
const TagSpec *nodeTagSpec(std::string_view name);
std::vector<std::string> nodeTagNames();
PortType nodeTagPortType(std::string_view name);
json::Json nodeTagDefaultValue(std::string_view name);
std::optional<std::string> nodeTagValueProblem(const TagSpec &spec, const json::Json &value);

}
