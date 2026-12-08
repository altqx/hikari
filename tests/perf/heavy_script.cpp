#include "heavy_script.h"

#include <QFile>

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>

namespace hikari::perf {

std::vector<std::byte> heavyScript()
{
    std::string s = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\nScaledBorderAndShadow: yes\n\n"
                    "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, "
                    "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, "
                    "Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
                    "Style: Sign,Titillium Web,64,&H00F0F0F0,&H000000FF,&H00202020,&H80000000,1,0,0,0,100,100,0,0,1,"
                    "4,3,5,40,40,40,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, "
                    "Effect, Text\n";
    char buf[512];
    for (int i = 0; i < 24; ++i) {
        const int x = 160 + (i % 6) * 320, y = 140 + (i / 6) * 260;
        std::snprintf(buf, sizeof buf,
                      "Dialogue: 0,0:00:00.00,0:01:00.00,Sign,,0,0,0,,{\\move(%d,%d,%d,%d)\\blur%d\\frz%d\\fad(300,300)"
                      "\\clip(m %d %d l %d %d %d %d %d %d)}Sign %d the heavy one\n"
                      "Dialogue: 1,0:00:00.00,0:01:00.00,Sign,,0,0,0,,{\\pos(%d,%d)\\blur2\\bord2\\p1}m 0 0 b 40 -30 "
                      "120 -30 160 0 b 120 30 40 30 0 0{\\p0}\n",
                      x, y, x + 40, y + 20, 2 + i % 4, (i * 7) % 30 - 15, x - 200, y - 120, x + 200, y - 100, x + 180,
                      y + 120, x - 180, y + 100, i, x, y + 60);
        s += buf;
    }
    std::vector<std::byte> out(s.size());
    std::memcpy(out.data(), s.data(), s.size());
    return out;
}

std::shared_ptr<const std::vector<std::byte>> testFont()
{
    QFile f(QStringLiteral(HIKARI_TEST_FONT));
    if (!f.open(QIODevice::ReadOnly))
        std::abort();
    const QByteArray d = f.readAll();
    auto bytes = std::make_shared<std::vector<std::byte>>(static_cast<std::size_t>(d.size()));
    std::memcpy(bytes->data(), d.constData(), bytes->size());
    return bytes;
}

}
