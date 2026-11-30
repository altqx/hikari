#pragma once

#include "hikari/application/resample.h"

#include <QImage>
#include <QString>

#include <functional>

class QQmlEngine;

namespace hikari::backends {
class LibassRenderer;
}

namespace hikari::app {

// One dialogue line and one sign as `choice` leaves them, `width` pixels wide: on `frame`, or a neutral
// picture when it is null; AsMade on the subtitles' own canvas.
QImage renderResolutionPreview(backends::LibassRenderer &renderer, const QImage &frame, application::Resolution subs,
                               application::Resolution video, application::ResolutionChoice choice,
                               const QString &line, const QString &sign, int width);

// image://resolutionpreview/<asMade|resample|keep|stretch|sizeOnly>?subs=WxH&video=WxH&line=…&sign=…&width=N
void attachResolutionPreview(QQmlEngine &engine, std::function<QImage()> frame);

}
