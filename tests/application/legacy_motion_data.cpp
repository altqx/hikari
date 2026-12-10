#include "legacy_motion_data.h"

#include <algorithm>
#include <cctype>
#include <charconv>
#include <cstdio>
#include <vector>

namespace hikari::legacy {

using application::MotionTrack;

namespace {

std::u8string widen(std::string_view text)
{
    return {reinterpret_cast<const char8_t *>(text.data()), text.size()};
}

std::optional<double> number(std::string_view text)
{
    double value = 0;
    const auto [end, error] = std::from_chars(text.data(), text.data() + text.size(), value);
    if (text.empty() || error != std::errc{} || end != text.data() + text.size())
        return std::nullopt;
    return value;
}

bool blank(char c)
{
    return c == ' ' || c == '\t';
}

std::vector<std::string_view> fields(std::string_view line)
{
    std::vector<std::string_view> out;
    std::size_t i = 0;
    while (i < line.size()) {
        while (i < line.size() && blank(line[i]))
            ++i;
        const std::size_t start = i;
        while (i < line.size() && !blank(line[i]))
            ++i;
        if (i > start)
            out.push_back(line.substr(start, i - start));
    }
    return out;
}

std::optional<double> setting(const std::vector<std::string_view> &lines, std::string_view label)
{
    for (const auto line : lines) {
        const auto parts = fields(line);
        std::string joined;
        for (std::size_t i = 0; i + 1 < parts.size(); ++i)
            joined += (i ? " " : "") + std::string(parts[i]);
        std::string lower = joined, want(label);
        std::ranges::transform(lower, lower.begin(), [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        std::ranges::transform(want, want.begin(), [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        if (parts.size() >= 2 && lower == want)
            return number(parts.back());
    }
    return std::nullopt;
}

}

std::optional<MotionTrack> parseMotionData(std::u8string_view text)
{
    std::vector<std::string_view> lines;
    const std::string_view all(reinterpret_cast<const char *>(text.data()), text.size());
    for (std::size_t start = 0; start < all.size();) {
        const std::size_t end = std::min(all.find_first_of("\r\n", start), all.size());
        if (end > start)
            lines.push_back(all.substr(start, end - start));
        start = end + 1;
    }
    if (lines.empty() || lines.front().find("Adobe After Effects 6.0 Keyframe Data") == std::string_view::npos)
        return std::nullopt;
    MotionTrack out;
    const auto width = setting(lines, "Source Width"), height = setting(lines, "Source Height");
    if (!width || !height || *width <= 0 || *height <= 0)
        return std::nullopt;
    out.width = static_cast<int>(*width);
    out.height = static_cast<int>(*height);
    out.fps = setting(lines, "Units Per Second").value_or(0);
    enum class Section { None, Position, Scale, Rotation } section = Section::None;
    for (const auto line : lines) {
        if (!blank(line.front())) {
            section = line == "Position" ? Section::Position
                      : line == "Scale"  ? Section::Scale
                      : line == "Rotation" ? Section::Rotation
                                           : Section::None;
            continue;
        }
        const auto parts = fields(line);
        if (parts.size() < 2 || !number(parts[0]))
            continue;
        const auto a = number(parts[1]);
        const auto b = parts.size() > 2 ? number(parts[2]) : std::nullopt;
        if (!a)
            return std::nullopt;
        switch (section) {
        case Section::Position:
            if (!b)
                return std::nullopt;
            out.x.push_back(*a);
            out.y.push_back(*b);
            break;
        case Section::Scale:
            out.scaleX.push_back(*a);
            out.scaleY.push_back(b.value_or(*a));
            break;
        case Section::Rotation:
            out.rotation.push_back(*a);
            break;
        case Section::None:
            break;
        }
    }
    const std::size_t n = out.x.size();
    if (n == 0 || out.scaleX.size() != n || out.rotation.size() != n)
        return std::nullopt;
    return out;
}

std::u8string writeMotionData(const MotionTrack &track)
{
    std::string out = "Adobe After Effects 6.0 Keyframe Data\n\n";
    char buffer[160];
    const auto line = [&](const char *format, auto... values) {
        const int n = std::snprintf(buffer, sizeof buffer, format, values...);
        out.append(buffer, static_cast<std::size_t>(std::max(n, 0)));
    };
    line("\tUnits Per Second\t%.6g\n", track.fps);
    line("\tSource Width\t%d\n", track.width);
    line("\tSource Height\t%d\n", track.height);
    out += "\tSource Pixel Aspect Ratio\t1\n\tComp Pixel Aspect Ratio\t1\n\nPosition\n\tFrame\tX pixels\tY pixels\tZ pixels\n";
    for (std::size_t i = 0; i < track.x.size(); ++i)
        line("\t%zu\t%f\t%f\t0\n", i, track.x[i], track.y[i]);
    out += "\nScale\n\tFrame\tX percent\tY percent\tZ percent\n";
    for (std::size_t i = 0; i < track.scaleX.size(); ++i)
        line("\t%zu\t%f\t%f\t0\n", i, track.scaleX[i], track.scaleY[i]);
    out += "\nRotation\n\tFrame\tDegrees\n";
    for (std::size_t i = 0; i < track.rotation.size(); ++i)
        line("\t%zu\t%f\n", i, track.rotation[i]);
    out += "\nEnd of Keyframe Data\n";
    return widen(out);
}

}
