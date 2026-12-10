#pragma once

#include <QByteArray>
#include <QString>

class QObject;

namespace hikari::themes {
enum class Type;
}

namespace hikari::ui::theme {
struct Roles;
using Type = themes::Type;
}

namespace hikari::app {

// launcher::parseLook reads this back.
QByteArray startupLook(const ui::theme::Roles &roles, ui::theme::Type type);
// On Windows, writes the current theme's look to `file` now and after every theme change while `context` lives.
void keepStartupLook(QObject *context, const QString &file);

}
