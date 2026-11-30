#include "hikari/app/resolution_preview.h"

#include "hikari/application/subtitle_render.h"
#include "hikari/backends/libass_renderer.h"

#include <QColor>
#include <QQmlEngine>
#include <QQuickImageProvider>
#include <QUrlQuery>

#include <algorithm>
#include <cmath>
#include <optional>

namespace hikari::app {

namespace {

std::u8string utf8(const QString &text)
{
    const QByteArray bytes = text.toUtf8();
    return std::u8string(bytes.begin(), bytes.end());
}

std::optional<application::Resolution> sizeOf(const QString &text)
{
    const auto parts = text.split(QLatin1Char('x'));
    if (parts.size() != 2)
        return std::nullopt;
    const application::Resolution size{parts[0].toInt(), parts[1].toInt()};
    if (size.width < 1 || size.height < 1)
        return std::nullopt;
    return size;
}

std::optional<application::ResolutionChoice> choiceOf(const QString &name)
{
    using enum application::ResolutionChoice;
    if (name == QLatin1String("asMade"))
        return AsMade;
    if (name == QLatin1String("resample"))
        return Resample;
    if (name == QLatin1String("keep"))
        return Keep;
    if (name == QLatin1String("stretch"))
        return Stretch;
    if (name == QLatin1String("sizeOnly"))
        return SizeOnly;
    return std::nullopt;
}

class ResolutionPreviewProvider : public QQuickImageProvider {
public:
    explicit ResolutionPreviewProvider(std::function<QImage()> frame)
        : QQuickImageProvider(QQuickImageProvider::Image), m_frame(std::move(frame))
    {
    }
    QImage requestImage(const QString &id, QSize *size, const QSize &requested) override
    {
        const qsizetype mark = id.indexOf(QLatin1Char('?'));
        const QUrlQuery query(mark < 0 ? QString() : id.mid(mark + 1));
        const auto choice = choiceOf(id.left(mark));
        const auto subs = sizeOf(query.queryItemValue(QStringLiteral("subs")));
        const auto video = sizeOf(query.queryItemValue(QStringLiteral("video")));
        QImage image;
        if (choice && subs && video) {
            const int width = requested.width() > 0 ? requested.width()
                                                    : std::clamp(query.queryItemValue(QStringLiteral("width")).toInt(), 16, 1280);
            image = renderResolutionPreview(m_renderer, m_frame ? m_frame() : QImage(), *subs, *video, *choice,
                                            query.queryItemValue(QStringLiteral("line"), QUrl::FullyDecoded),
                                            query.queryItemValue(QStringLiteral("sign"), QUrl::FullyDecoded), width);
        }
        if (size)
            *size = image.size();
        return image;
    }

private:
    std::function<QImage()> m_frame;
    backends::LibassRenderer m_renderer;
};

}

QImage renderResolutionPreview(backends::LibassRenderer &renderer, const QImage &frame, application::Resolution subs,
                               application::Resolution video, application::ResolutionChoice choice,
                               const QString &line, const QString &sign, int width)
{
    const bool asMade = choice == application::ResolutionChoice::AsMade;
    const application::Resolution canvas = asMade ? subs : video;
    const int height = std::max(1, int(std::lround(double(width) * canvas.height / canvas.width)));
    QImage image = !asMade && !frame.isNull()
                       ? frame.scaled(width, height, Qt::IgnoreAspectRatio, Qt::SmoothTransformation)
                             .convertToFormat(QImage::Format_ARGB32_Premultiplied)
                       : QImage(width, height, QImage::Format_ARGB32_Premultiplied);
    if (asMade || frame.isNull())
        image.fill(QColor(0x4a, 0x50, 0x58));
    const auto script = application::resolutionPreviewScript(subs, video, choice, utf8(line), utf8(sign));
    application::RenderSnapshot snapshot;
    snapshot.script = script;
    // Format_ARGB32's bytes are B, G, R, A on little-endian.
    static_assert(Q_BYTE_ORDER == Q_LITTLE_ENDIAN);
    if (renderer.prepare(std::move(snapshot)))
        if (const auto overlay = application::renderOverlay(renderer, core::DocumentTime(1'000'000),
                                                            {width, height, canvas.width, canvas.height}))
            application::compositeOverlay(*overlay, image.bits(), width, height, image.bytesPerLine());
    return image;
}

void attachResolutionPreview(QQmlEngine &engine, std::function<QImage()> frame)
{
    engine.addImageProvider(QStringLiteral("resolutionpreview"), new ResolutionPreviewProvider(std::move(frame)));
}

}
