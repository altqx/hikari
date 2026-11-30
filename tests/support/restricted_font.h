#pragma once

#include <QByteArray>
#include <QtGlobal>

namespace hikari::testing {

inline QByteArray restrictedFont()
{
    QByteArray font;
    const auto put = [&](quint32 value, int width) {
        for (int shift = (width - 1) * 8; shift >= 0; shift -= 8)
            font.append(char((value >> shift) & 0xFF));
    };
    put(0x00010000, 4);
    put(1, 2);
    put(0, 6);
    put(0x4F532F32, 4);
    put(0, 4);
    put(28, 4);
    put(10, 4);
    put(0x0004, 2);
    put(500, 2);
    put(400, 2);
    put(5, 2);
    put(0x0002, 2);
    return font;
}

}
