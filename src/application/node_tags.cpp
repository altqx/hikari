#include "hikari/application/node_tags.h"

#include <algorithm>
#include <array>
#include <cmath>

namespace hikari::application {

using json::Json;

namespace {

constexpr std::nullopt_t none = std::nullopt;

constexpr std::array<TagSpec, 51> kTagSpecs{{
    {"an", TagValueKind::Integer, "", 1.0, 9.0, 2.0},
    {"pos", TagValueKind::Point, "", none, none, 0.0},
    {"org", TagValueKind::Point, "", none, none, 0.0},
    {"clip", TagValueKind::Clip, "", none, none, 0.0},
    {"iclip", TagValueKind::Clip, "", none, none, 0.0},
    {"1c", TagValueKind::Colour, "", none, none, 0.0},
    {"2c", TagValueKind::Colour, "", none, none, 0.0},
    {"3c", TagValueKind::Colour, "", none, none, 0.0},
    {"4c", TagValueKind::Colour, "", none, none, 0.0},
    {"1a", TagValueKind::Alpha, "", 0.0, 255.0, 0.0},
    {"2a", TagValueKind::Alpha, "", 0.0, 255.0, 0.0},
    {"3a", TagValueKind::Alpha, "", 0.0, 255.0, 0.0},
    {"4a", TagValueKind::Alpha, "", 0.0, 255.0, 0.0},
    {"alpha", TagValueKind::Alpha, "", 0.0, 255.0, 0.0},
    {"bord", TagValueKind::Number, "px", 0.0, none, 2.0},
    {"xbord", TagValueKind::Number, "px", 0.0, none, 2.0},
    {"ybord", TagValueKind::Number, "px", 0.0, none, 2.0},
    {"shad", TagValueKind::Number, "px", 0.0, none, 2.0},
    {"xshad", TagValueKind::Number, "px", none, none, 0.0},
    {"yshad", TagValueKind::Number, "px", none, none, 0.0},
    {"be", TagValueKind::Number, "", 0.0, none, 0.0},
    {"blur", TagValueKind::Number, "px", 0.0, none, 0.0},
    {"fs", TagValueKind::Number, "px", 0.0, none, 40.0},
    {"fscx", TagValueKind::Number, "%", 0.0, none, 100.0},
    {"fscy", TagValueKind::Number, "%", 0.0, none, 100.0},
    {"fsp", TagValueKind::Number, "px", none, none, 0.0},
    {"frx", TagValueKind::Number, "°", none, none, 0.0},
    {"fry", TagValueKind::Number, "°", none, none, 0.0},
    {"frz", TagValueKind::Number, "°", none, none, 0.0},
    {"fax", TagValueKind::Number, "", none, none, 0.0},
    {"fay", TagValueKind::Number, "", none, none, 0.0},
    {"b", TagValueKind::Integer, "", 0.0, 900.0, 1.0},
    {"i", TagValueKind::Integer, "", 0.0, 1.0, 1.0},
    {"u", TagValueKind::Integer, "", 0.0, 1.0, 1.0},
    {"s", TagValueKind::Integer, "", 0.0, 1.0, 1.0},
    {"q", TagValueKind::Integer, "", 0.0, 3.0, 0.0},
    {"p", TagValueKind::Integer, "", 0.0, none, 1.0},
    {"k", TagValueKind::Number, "cs", 0.0, none, 0.0},
    {"kf", TagValueKind::Number, "cs", 0.0, none, 0.0},
    {"ko", TagValueKind::Number, "cs", 0.0, none, 0.0},
    {"K", TagValueKind::Number, "cs", 0.0, none, 0.0},
    {"fn", TagValueKind::Font, "", none, none, 0.0},
    {"r", TagValueKind::Style, "", none, none, 0.0},
    {"raw", TagValueKind::Raw, "", none, none, 0.0},
    {"kt", TagValueKind::Number, "cs", 0.0, none, 0.0},
    {"fe", TagValueKind::Integer, "", 0.0, 255.0, 1.0},
    {"pbo", TagValueKind::Number, "px", none, none, 0.0},
    {"a", TagValueKind::Integer, "", 1.0, 11.0, 2.0},
    {"fr", TagValueKind::Number, "°", none, none, 0.0},
    {"c", TagValueKind::Colour, "", none, none, 0.0},
    {"fade", TagValueKind::Fade7, "", none, none, 0.0},
}};

bool isHexColour(const Json &value)
{
    if (!value.isString() || value.asString().size() != 7 || value.asString()[0] != '#')
        return false;
    return std::ranges::all_of(value.asString().substr(1), [](char c) {
        return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F');
    });
}

bool isWhole(const Json &value)
{
    return value.isInt() || (value.isNumber() && std::isfinite(value.asNumber()) &&
                             value.asNumber() == std::floor(value.asNumber()));
}

bool isFiniteNumbers(const Json &value, std::size_t count)
{
    if (!value.isArray() || value.asArray().size() != count)
        return false;
    return std::ranges::all_of(value.asArray(), [](const Json &v) { return v.isNumber() && std::isfinite(v.asNumber()); });
}

}

std::span<const TagSpec> nodeTagSpecs()
{
    return kTagSpecs;
}

const TagSpec *nodeTagSpec(std::string_view name)
{
    const auto it = std::ranges::find(kTagSpecs, name, &TagSpec::name);
    return it == kTagSpecs.end() ? nullptr : &*it;
}

std::vector<std::string> nodeTagNames()
{
    std::vector<std::string> out;
    out.reserve(kTagSpecs.size());
    for (const TagSpec &spec : kTagSpecs)
        out.emplace_back(spec.name);
    return out;
}

PortType nodeTagPortType(std::string_view name)
{
    const TagSpec *spec = nodeTagSpec(name);
    if (!spec)
        return PortType::Number;
    switch (spec->kind) {
    case TagValueKind::Number:
    case TagValueKind::Integer:
        return PortType::Number;
    case TagValueKind::Alpha:
        return PortType::Alpha;
    case TagValueKind::Colour:
        return PortType::Colour;
    case TagValueKind::Point:
        return PortType::Point;
    case TagValueKind::Clip:
        return PortType::Drawing;
    case TagValueKind::Font:
    case TagValueKind::Style:
    case TagValueKind::Raw:
    case TagValueKind::Fade7:
        return PortType::Text;
    }
    return PortType::Number;
}

Json nodeTagDefaultValue(std::string_view name)
{
    const TagSpec *spec = nodeTagSpec(name);
    if (!spec)
        return Json(0);
    switch (spec->kind) {
    case TagValueKind::Number:
        return Json(spec->numberDefault);
    case TagValueKind::Integer:
    case TagValueKind::Alpha:
        return Json(static_cast<std::int64_t>(spec->numberDefault));
    case TagValueKind::Colour:
        return Json("#FFFFFF");
    case TagValueKind::Point:
        return Json::array({Json(0), Json(0)});
    case TagValueKind::Clip:
        return Json::array({Json(0), Json(0), Json(0), Json(0)});
    case TagValueKind::Font:
    case TagValueKind::Style:
    case TagValueKind::Raw:
        return Json("");
    case TagValueKind::Fade7:
        return Json::array({Json(255), Json(0), Json(255), Json(0), Json(300), Json(700), Json(1000)});
    }
    return Json(0);
}

std::optional<std::string> nodeTagValueProblem(const TagSpec &spec, const Json &value)
{
    switch (spec.kind) {
    case TagValueKind::Number:
        if (!value.isNumber() || !std::isfinite(value.asNumber()))
            return "is not a finite number";
        if (spec.minimum && value.asNumber() < *spec.minimum)
            return "is below its minimum";
        if (spec.maximum && value.asNumber() > *spec.maximum)
            return "is above its maximum";
        return std::nullopt;
    case TagValueKind::Integer:
        if (!isWhole(value))
            return "is not a whole number";
        if (spec.minimum && value.asNumber() < *spec.minimum)
            return "is below its minimum";
        if (spec.maximum && value.asNumber() > *spec.maximum)
            return "is above its maximum";
        return std::nullopt;
    case TagValueKind::Alpha:
        if (!isWhole(value) || value.asNumber() < 0 || value.asNumber() > 255)
            return "is not an alpha from 0 to 255";
        return std::nullopt;
    case TagValueKind::Colour:
        return isHexColour(value) ? std::nullopt : std::optional<std::string>("is not a colour as #RRGGBB");
    case TagValueKind::Point:
        return isFiniteNumbers(value, 2) ? std::nullopt : std::optional<std::string>("is not a point as [x, y]");
    case TagValueKind::Clip:
        if (value.isString() || isFiniteNumbers(value, 4))
            return std::nullopt;
        return "is not a rectangle [x1, y1, x2, y2] or drawing text";
    case TagValueKind::Font:
    case TagValueKind::Style:
    case TagValueKind::Raw:
        return value.isString() ? std::nullopt : std::optional<std::string>("is not text");
    case TagValueKind::Fade7:
        if (!isFiniteNumbers(value, 7))
            return "is not 7 fade values [a1, a2, a3, t1, t2, t3, t4]";
        for (int i = 0; i < 3; ++i)
            if (!isWhole(value.asArray()[i]) || value.asArray()[i].asNumber() < 0 || value.asArray()[i].asNumber() > 255)
                return "has a fade alpha outside 0 to 255";
        return std::nullopt;
    }
    return std::nullopt;
}

}
