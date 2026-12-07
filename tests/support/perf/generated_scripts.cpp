#include "generated_scripts.h"

#include <cstdio>

namespace hikari::perf {

namespace {

std::string timestamp(long long ms)
{
    char buffer[32];
    std::snprintf(buffer, sizeof buffer, "%lld:%02lld:%02lld.%02lld", ms / 3'600'000, ms / 60'000 % 60, ms / 1'000 % 60,
                  ms / 10 % 100);
    return buffer;
}

std::string mixedText(int i)
{
    std::string text;
    if (i % 10 == 0)
        text += "{\\pos(" + std::to_string(320 + i % 640) + "," + std::to_string(40 + i % 600) + ")\\c&H" +
                std::to_string(100000 + i % 800000) + "&}";
    if (i % 13 == 0)
        text += "{hidden note " + std::to_string(i) + "}";
    text += "{\\i1}Line " + std::to_string(i) + "{\\i0} with some text";
    if (i % 7 == 0)
        for (int k = 0; k < 6; ++k)
            text += " and a longer clause that wraps across the Grid column";
    if (i % 17 == 0)
        text += "\\Nsecond row";
    return text;
}

std::string karaokeText(int i)
{
    static const char *const syllables[] = {"ka", "ra", "o", "ke", "no", "u", "ta", "wo", "ki", "mi", "ni"};
    std::string text;
    for (int s = 0; s < 12; ++s)
        text += "{\\k" + std::to_string(15 + (i + s) % 20) + "}" + syllables[(i + s) % 11];
    return text;
}

}

std::string generatedAss(int lines, ScriptKind kind)
{
    std::string s = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n"
                    "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, "
                    "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, "
                    "Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
                    "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,"
                    "2,20,20,20,1\n\n"
                    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    for (int i = 0; i < lines; ++i) {
        const long long start = static_cast<long long>(i) * 1'000;
        const bool comment = kind == ScriptKind::Mixed && i % 50 == 0;
        s += comment ? "Comment: 0," : "Dialogue: 0,";
        s += timestamp(start) + "," + timestamp(start + 900) + ",Default,,0,0,0,,";
        s += kind == ScriptKind::Karaoke ? karaokeText(i) : mixedText(i);
        s += '\n';
    }
    return s;
}

}
