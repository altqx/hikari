#include "icon_theme.h"

#include "hikari-icon-cache-bridge/src/lib.rs.h"
#include "rust/cxx.h"
#include "settings_store.h"
#include "theme.h"

#include <QCoreApplication>
#include <QFile>
#include <QGuiApplication>
#include <QHash>
#include <QIcon>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QPixmap>
#include <QQuickWindow>
#include <QSGImageNode>
#include <QSGTexture>
#include <QWindow>
#include <QtQml/qqmlengine.h>

#include <algorithm>
#include <atomic>
#include <cmath>
#include <mutex>

namespace hikari::ui {

namespace icons {

namespace {

struct Entry {
    QString label;
    bool mirror = false;
};

struct Manifest {
    QStringList roles;
    QHash<QString, Entry> entries;
};

const Manifest &manifest()
{
    static const Manifest loaded = [] {
        Manifest m;
        QFile file(QStringLiteral(":/qt/qml/Hikari/Ui/icons/manifest.json"));
        if (!file.open(QIODevice::ReadOnly))
            return m;
        const auto icons = QJsonDocument::fromJson(file.readAll()).object().value(QLatin1String("icons")).toArray();
        for (const auto &value : icons) {
            const auto icon = value.toObject();
            const QString role = icon.value(QLatin1String("role")).toString();
            m.roles << role;
            m.entries.insert(role, {icon.value(QLatin1String("label")).toString(), icon.value(QLatin1String("mirror")).toBool()});
        }
        return m;
    }();
    return loaded;
}

}

namespace {

class Hub : public QObject {
    Q_OBJECT
public:
    static Hub &get()
    {
        static QPointer<Hub> hub;
        if (!hub)
            hub = new Hub(QCoreApplication::instance());
        return *hub;
    }

    const PluginIconTheme *active() const
    {
        const QString id = previewId ? *previewId
                           : settings ? settings->value(QLatin1String(kThemeSetting)).toString() : QString();
        const auto it = std::ranges::find(themes, id, &PluginIconTheme::id);
        return it == themes.end() ? nullptr : &*it;
    }

    void bump()
    {
        generation.fetch_add(1, std::memory_order_release);
        icons::clearCache();
        emit changed();
    }

    std::vector<PluginIconTheme> themes;
    QHash<QString, QByteArray> own;
    QPointer<SettingsStore> settings;
    std::optional<QString> previewId;
    std::atomic<int> generation{0};

signals:
    void changed();

private:
    using QObject::QObject;
};

constexpr QLatin1StringView kOwnPrefix("own:");
constexpr QLatin1StringView kPluginPrefix("plugin:");

}

void installTheme(PluginIconTheme theme)
{
    auto &list = Hub::get().themes;
    const auto it = std::ranges::find(list, theme.id, &PluginIconTheme::id);
    if (it != list.end() && it->title == theme.title && it->plugin == theme.plugin && it->icons == theme.icons)
        return;
    if (it != list.end())
        *it = std::move(theme);
    else
        list.push_back(std::move(theme));
    Hub::get().bump();
}

void uninstallTheme(const QString &id)
{
    Hub &hub = Hub::get();
    if (std::erase_if(hub.themes, [&id](const PluginIconTheme &t) { return t.id == id; }) == 0)
        return;
    if (hub.settings && hub.settings->value(QLatin1String(kThemeSetting)).toString() == id)
        hub.settings->setValue(QLatin1String(kThemeSetting), QLatin1String(kBuiltinTheme));
    hub.bump();
}

const std::vector<PluginIconTheme> &themes()
{
    return Hub::get().themes;
}

void setOwnIcons(QHash<QString, QByteArray> icons)
{
    Hub &hub = Hub::get();
    if (icons == hub.own)
        return;
    hub.own = std::move(icons);
    hub.bump();
}

QString pluginIconRole(const QString &plugin, const QString &icon)
{
    return icon.startsWith(kOwnPrefix) ? kPluginPrefix + plugin + QLatin1Char(':') + icon.mid(kOwnPrefix.size()) : icon;
}

void useSettings(SettingsStore *settings)
{
    Hub &hub = Hub::get();
    if (hub.settings)
        QObject::disconnect(hub.settings, nullptr, &hub, nullptr);
    hub.settings = settings;
    if (settings)
        QObject::connect(settings, &SettingsStore::changed, &hub, [&hub](const QString &id) {
            if (id == QLatin1String(kThemeSetting))
                hub.bump();
        });
    hub.bump();
}

void preview(const QString &id)
{
    Hub &hub = Hub::get();
    if (hub.previewId == id)
        return;
    hub.previewId = id;
    hub.bump();
}

void endPreview()
{
    Hub &hub = Hub::get();
    if (!hub.previewId)
        return;
    hub.previewId.reset();
    hub.bump();
}

int generation()
{
    return Hub::get().generation.load(std::memory_order_acquire);
}

void onChanged(QObject *context, std::function<void()> slot)
{
    QObject::connect(&Hub::get(), &Hub::changed, context, std::move(slot));
}

QString resourcePath(const QString &role)
{
    return QStringLiteral(":/qt/qml/Hikari/Ui/icons/") + role + QStringLiteral(".svg");
}

QStringList roles()
{
    return manifest().roles;
}

bool exists(const QString &role)
{
    return manifest().entries.contains(role) || Hub::get().own.contains(role);
}

QString label(const QString &role)
{
    return manifest().entries.value(role).label;
}

bool mirrors(const QString &role)
{
    return manifest().entries.value(role).mirror;
}

QByteArray source(const QString &role)
{
    static std::mutex mutex;
    static QHash<QString, QByteArray> cache;
    if (const auto own = Hub::get().own.constFind(role); own != Hub::get().own.cend())
        return *own;
    if (!exists(role))
        return {};
    if (const PluginIconTheme *theme = Hub::get().active())
        if (const auto icon = theme->icons.constFind(role); icon != theme->icons.cend())
            return *icon;
    std::lock_guard lock(mutex);
    auto it = cache.find(role);
    if (it == cache.end()) {
        QFile file(resourcePath(role));
        it = cache.insert(role, file.open(QIODevice::ReadOnly) ? file.readAll() : QByteArray());
    }
    return *it;
}

namespace {

constexpr std::size_t kDefaultCacheBytes = 8 * 1024 * 1024;
constexpr int kMaxIconSide = 1024;

std::uint32_t colourRgb(const QColor &c)
{
    return (static_cast<std::uint32_t>(c.red()) << 16) | (static_cast<std::uint32_t>(c.green()) << 8)
         | static_cast<std::uint32_t>(c.blue());
}

const ::rust::Box<hikari::rust::icon_cache::IconCache> &iconCache()
{
    static const ::rust::Box<hikari::rust::icon_cache::IconCache> cache =
        hikari::rust::icon_cache::new_cache(kDefaultCacheBytes);
    return cache;
}

}

QByteArray tint(const QByteArray &svg, const QColor &colour, const QColor &accent)
{
    try {
        const ::rust::Slice<const std::uint8_t> bytes(reinterpret_cast<const std::uint8_t *>(svg.constData()),
                                                      static_cast<std::size_t>(svg.size()));
        const ::rust::Vec<std::uint8_t> out = hikari::rust::icon_cache::tint_svg(bytes, colourRgb(colour), colourRgb(accent));
        return QByteArray(reinterpret_cast<const char *>(out.data()), static_cast<qsizetype>(out.size()));
    } catch (const ::rust::Error &) {
        return {};
    }
}

QImage render(const QString &role, QSize pixels, const QColor &colour, const QColor &accent, bool mirrored)
{
    if (pixels.width() <= 0 || pixels.height() <= 0 || pixels.width() > kMaxIconSide || pixels.height() > kMaxIconSide)
        return {};
    QImage image(pixels, QImage::Format_RGBA8888_Premultiplied);
    const auto expected = static_cast<std::size_t>(pixels.width()) * static_cast<std::size_t>(pixels.height()) * 4;
    if (image.isNull() || static_cast<std::size_t>(image.sizeInBytes()) != expected)
        return {};
    const QByteArray roleUtf8 = role.toUtf8();
    const ::rust::Str roleStr(roleUtf8.constData(), static_cast<std::size_t>(roleUtf8.size()));
    const hikari::rust::icon_cache::IconKey key{colourRgb(colour), colourRgb(accent),
                                                static_cast<std::uint16_t>(pixels.width()),
                                                static_cast<std::uint16_t>(pixels.height()), mirrored};
    ::rust::Slice<std::uint8_t> out(image.bits(), expected);
    try {
        const auto &cache = iconCache();
        if (hikari::rust::icon_cache::lookup(*cache, roleStr, key, out))
            return image;
        const QByteArray svg = source(role);
        if (svg.isEmpty())
            return {};
        const ::rust::Slice<const std::uint8_t> svgBytes(reinterpret_cast<const std::uint8_t *>(svg.constData()),
                                                         static_cast<std::size_t>(svg.size()));
        if (!hikari::rust::icon_cache::render_and_insert(*cache, roleStr, key, svgBytes, out))
            return {};
        return image;
    } catch (const ::rust::Error &) {
        return {};
    }
}

CacheStats cacheStats()
{
    try {
        const auto s = hikari::rust::icon_cache::stats(*iconCache());
        return {s.hits, s.misses, s.renders, s.evictions, s.entries, s.bytes};
    } catch (const ::rust::Error &) {
        return {};
    }
}

void clearCache()
{
    try {
        hikari::rust::icon_cache::clear(*iconCache());
    } catch (const ::rust::Error &) {
    }
}

}

IconTheme::IconTheme(QObject *parent) : QObject(parent)
{
    theme::onChanged(this, [this] { refresh(); });
    icons::onChanged(this, [this] {
        for (const auto &[window, role] : std::as_const(m_windows))
            if (window)
                applyWindowIcon(window, role);
        emit changed();
    });
    refresh();
}

QVariantList IconTheme::themes() const
{
    QVariantList out;
    for (const icons::PluginIconTheme &t : icons::themes())
        out << QVariantMap{{QStringLiteral("id"), t.id}, {QStringLiteral("title"), t.title}, {QStringLiteral("plugin"), t.plugin},
                           {QStringLiteral("covers"), t.icons.size()}};
    return out;
}

IconTheme *IconTheme::create(QQmlEngine *engine, QJSEngine *)
{
    if (!engine->imageProvider(QLatin1String(IconImageProvider::kId)))
        engine->addImageProvider(QLatin1String(IconImageProvider::kId), new IconImageProvider);
    return new IconTheme(engine);
}

QUrl IconTheme::image(const QString &role, const QColor &colour, const QColor &accent, bool mirrored) const
{
    const auto hex = [](const QColor &c) { return c.name(QColor::HexRgb).mid(1); };
    return QUrl(QStringLiteral("image://%1/%2/%3/%4/%5/%6")
                    .arg(QLatin1String(IconImageProvider::kId), role, hex(colour), hex(accent),
                         mirrored ? QStringLiteral("1") : QStringLiteral("0"), QString::number(icons::generation())));
}

void IconTheme::setWindowIcon(QObject *object, const QString &role)
{
    auto *window = qobject_cast<QWindow *>(object);
    if (!window || !icons::exists(role))
        return;
    m_windows.removeIf([window](const auto &entry) { return !entry.first || entry.first == window; });
    m_windows.append({window, role});
    applyWindowIcon(window, role);
}

void IconTheme::applyWindowIcon(QWindow *window, const QString &role) const
{
    QIcon icon;
    for (const int side : {16, 20, 24, 32, 40, 48, 64}) {
        const QImage rendered = icons::render(role, QSize(side, side), normal(), accent());
        if (!rendered.isNull())
            icon.addPixmap(QPixmap::fromImage(rendered));
    }
    window->setIcon(icon);
}

std::array<QColor, 3> IconTheme::colours()
{
    const auto &roles = theme::current().roles;
    return {roles.text, roles.accent, roles.disabled};
}

void IconTheme::refresh()
{
    const auto next = colours();
    if (next == m_colours)
        return;
    m_colours = next;
    for (const auto &[window, role] : std::as_const(m_windows))
        if (window)
            applyWindowIcon(window, role);
    emit changed();
}

IconImageProvider::IconImageProvider() : QQuickImageProvider(QQuickImageProvider::Image) {}

QImage IconImageProvider::requestImage(const QString &id, QSize *size, const QSize &requestedSize)
{
    const QStringList parts = id.split(QLatin1Char('/'));
    QSize pixels(16, 16);
    if (requestedSize.width() > 0 || requestedSize.height() > 0) {
        const int side = std::max(requestedSize.width(), requestedSize.height());
        pixels = QSize(requestedSize.width() > 0 ? requestedSize.width() : side,
                       requestedSize.height() > 0 ? requestedSize.height() : side);
    }
    if (size)
        *size = pixels;
    if (parts.size() != 5 || !icons::exists(parts[0])) {
        QImage blank(pixels, QImage::Format_ARGB32_Premultiplied);
        blank.fill(Qt::transparent);
        return blank;
    }
    const auto colour = [](const QString &hex) { return QColor(QLatin1Char('#') + hex); };
    QImage image = icons::render(parts[0], pixels, colour(parts[1]), colour(parts[2]), parts[3] == QLatin1String("1"));
    if (image.isNull()) {
        image = QImage(pixels, QImage::Format_RGBA8888_Premultiplied);
        image.fill(Qt::transparent);
    }
    return image;
}

namespace {

struct TextureKey {
    QString role;
    std::uint32_t colour = 0;
    std::uint32_t accent = 0;
    int width = 0;
    int height = 0;
    bool mirrored = false;
    bool operator==(const TextureKey &) const = default;
};

std::size_t qHash(const TextureKey &k, std::size_t seed = 0) noexcept
{
    return qHashMulti(seed, k.role, k.colour, k.accent, k.width, k.height, k.mirrored);
}

struct WindowTextures {
    int generation = -1;
    QHash<TextureKey, QSGTexture *> current;
    std::vector<QSGTexture *> retired;

    ~WindowTextures()
    {
        qDeleteAll(current);
        qDeleteAll(retired);
    }
};

struct TextureStore {
    std::mutex mutex;
    QHash<QQuickWindow *, WindowTextures *> windows;

    ~TextureStore() { qDeleteAll(windows); }

    static TextureStore &get()
    {
        static TextureStore store;
        return store;
    }

    void erase(QQuickWindow *window)
    {
        std::unique_ptr<WindowTextures> removed;
        {
            std::lock_guard lock(mutex);
            if (auto it = windows.find(window); it != windows.end()) {
                removed.reset(*it);
                windows.erase(it);
            }
        }
    }

    QSGTexture *textureFor(QQuickWindow *window, const QString &role, QSize pixels, const QColor &colour,
                           const QColor &accent, bool mirrored)
    {
        const TextureKey key{role,
                             (static_cast<std::uint32_t>(colour.red()) << 16)
                                 | (static_cast<std::uint32_t>(colour.green()) << 8)
                                 | static_cast<std::uint32_t>(colour.blue()),
                             (static_cast<std::uint32_t>(accent.red()) << 16)
                                 | (static_cast<std::uint32_t>(accent.green()) << 8)
                                 | static_cast<std::uint32_t>(accent.blue()),
                             pixels.width(), pixels.height(), mirrored};
        const int gen = icons::generation();
        WindowTextures *wt = nullptr;
        {
            std::lock_guard lock(mutex);
            auto it = windows.find(window);
            if (it == windows.end()) {
                wt = new WindowTextures;
                wt->generation = gen;
                windows.insert(window, wt);
                QObject::connect(window, &QQuickWindow::sceneGraphInvalidated, window,
                                 [window] { TextureStore::get().erase(window); }, Qt::DirectConnection);
            } else {
                wt = *it;
            }
        }
        if (wt->generation != gen) {
            for (QSGTexture *tex : std::as_const(wt->current))
                wt->retired.push_back(tex);
            wt->current.clear();
            wt->generation = gen;
        }
        if (auto it = wt->current.find(key); it != wt->current.end())
            return *it;
        const QImage image = icons::render(role, pixels, colour, accent, mirrored);
        if (image.isNull())
            return nullptr;
        QSGTexture *tex = window->createTextureFromImage(image, QQuickWindow::TextureCanUseAtlas);
        if (!tex)
            return nullptr;
        wt->current.insert(key, tex);
        return tex;
    }
};

}

TintedSvg::TintedSvg(QQuickItem *parent) : QQuickItem(parent)
{
    setFlag(ItemHasContents, true);
    icons::onChanged(this, [this] { update(); });
}

TintedSvg::~TintedSvg() = default;

void TintedSvg::setIconRole(const QString &role)
{
    if (role == m_role)
        return;
    m_role = role;
    update();
    emit iconRoleChanged();
}

void TintedSvg::setColor(const QColor &colour)
{
    if (colour == m_colour)
        return;
    m_colour = colour;
    update();
    emit colorChanged();
}

void TintedSvg::setAccentColor(const QColor &colour)
{
    if (colour == m_accent)
        return;
    m_accent = colour;
    update();
    emit accentColorChanged();
}

void TintedSvg::setMirrored(bool mirrored)
{
    if (mirrored == m_mirrored)
        return;
    m_mirrored = mirrored;
    update();
    emit mirroredChanged();
}

void TintedSvg::geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry)
{
    QQuickItem::geometryChange(newGeometry, oldGeometry);
    if (newGeometry.size() != oldGeometry.size())
        update();
}

void TintedSvg::itemChange(ItemChange change, const ItemChangeData &value)
{
    QQuickItem::itemChange(change, value);
    if (change == ItemDevicePixelRatioHasChanged || change == ItemSceneChange || change == ItemVisibleHasChanged)
        update();
}

QSGNode *TintedSvg::updatePaintNode(QSGNode *oldNode, UpdatePaintNodeData *)
{
    QQuickWindow *win = window();
    if (!win || width() <= 0 || height() <= 0 || !icons::exists(m_role)) {
        delete oldNode;
        return nullptr;
    }
    const qreal dpr = win->effectiveDevicePixelRatio();
    const QSize pixels(std::max(1, qRound(width() * dpr)), std::max(1, qRound(height() * dpr)));
    QSGTexture *texture = TextureStore::get().textureFor(win, m_role, pixels, m_colour, m_accent, m_mirrored);
    if (!texture) {
        delete oldNode;
        return nullptr;
    }
    auto *node = static_cast<QSGImageNode *>(oldNode);
    if (!node) {
        node = win->createImageNode();
        node->setOwnsTexture(false);
        node->setFiltering(QSGTexture::Linear);
    }
    if (node->texture() != texture)
        node->setTexture(texture);
    const QRectF rect = boundingRect();
    if (node->rect() != rect)
        node->setRect(rect);
    return node;
}

}

#include "icon_theme.moc"
