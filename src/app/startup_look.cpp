#include "hikari/app/startup_look.h"
#include "theme.h"

#include <QFile>
#include <QSaveFile>

namespace hikari::app {

QByteArray startupLook(const ui::theme::Roles &roles, ui::theme::Type type)
{
    QByteArray out;
    for (const QColor &colour : {roles.background, roles.text, roles.muted})
        out += colour.name(QColor::HexRgb).toLatin1() + ' ';
    const std::string_view name = themes::typeName(type);
    out.append(name.data(), qsizetype(name.size()));
    out += '\n';
    return out;
}

void keepStartupLook([[maybe_unused]] QObject *context, [[maybe_unused]] const QString &file)
{
#ifdef _WIN32
    const auto write = [file] {
        const auto &state = ui::theme::current();
        const QByteArray look = startupLook(state.roles, state.type);
        QFile existing(file);
        if (existing.open(QIODevice::ReadOnly) && existing.readAll() == look)
            return;
        QSaveFile out(file);
        if (out.open(QIODevice::WriteOnly) && out.write(look) == look.size())
            out.commit();
    };
    write();
    ui::theme::onChanged(context, write);
#endif
}

}
