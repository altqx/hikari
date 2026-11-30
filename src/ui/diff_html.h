#pragma once

#include <QString>

namespace hikari::ui {

/// The word diff as rich text: removed words struck in the danger colour, added ones on a success tint.
QString diffHtml(const QString &before, const QString &after);

}
